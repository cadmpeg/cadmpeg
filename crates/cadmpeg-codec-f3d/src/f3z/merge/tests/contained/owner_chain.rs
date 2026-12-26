// SPDX-License-Identifier: Apache-2.0
//! Own component paths whose owners come from their closing chain.

use std::collections::{BTreeMap, BTreeSet};

use super::{
    local_carrier, occurrence, owned, place_reference, placed_reference_edit, translation,
    with_owned, ROLE,
};
use crate::loss::F3dLossCode;
use crate::test_support::own_path_fixture::own_pose;
use crate::xref::operation_pose::OperationPose;
use cadmpeg_f3d_native::records::xref::XrefOwnedPose;

const OWNER: &str = "f3d:Design/BulkStream.dat:design-component-occurrence#9222";

fn chained(record: u64, owners: &[u64], x_cm: f64) -> XrefOwnedPose {
    let chain = owners.iter().copied().chain([8506]).collect::<Vec<_>>();
    own_pose(record, ROLE, 8506, &chain, translation(x_cm, 4.0, 0.0))
}

fn x_of(transform: cadmpeg_ir::transform::Transform) -> f64 {
    transform.rows()[0][3]
}

#[test]
fn a_complete_present_chain_places_its_instance_and_another_chain_does_not() {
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
fn a_chained_pose_is_placed_below_the_operation_pose_of_its_owner() {
    let chain = with_owned(Vec::new(), vec![chained(11, &[9300, 9222], 20.0)]);
    let listed = with_owned(
        Vec::new(),
        vec![owned(11, &[9222], translation(20.0, 4.0, 0.0))],
    );
    assert!(!super::super::super::places_before_operation_tables(&chain));
    assert!(super::super::super::places_before_operation_tables(&listed));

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
            record: None,
            overruled: false,
            container_unconfirmed: false,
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
        (listed(&[9222]), false, false),
        (listed(&[9222, 9300]), false, false),
        (listed(&[9300]), true, false),
        (chained(11, &[9300, 9222], 20.0), false, false),
        (chained(11, &[9222], 20.0), true, false),
        (chained(11, &[7, 9222], 20.0), false, false),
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
            source.owner = Some(cadmpeg_f3d_native::records::xref::XrefLocalOwner {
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

    // An owner that only a fixed frame with a source reference places gives no
    // mark.
    let [outer, ..] = &carriers;
    let sourced_owner = [outer.clone(), sourced_inner];
    sources.occurrences = &sourced_owner;
    let mut reference = with_owned(Vec::new(), vec![listed(&[9300])]);
    let source = reference.placement_source.as_mut().unwrap();
    STREAM.clone_into(&mut source.stream);
    source.owner = Some(cadmpeg_f3d_native::records::xref::XrefLocalOwner {
        target: 52,
        type_guid: None,
    });
    let mut references = [reference];
    let mut losses = Vec::new();
    crate::xref_compose::superseded::mark(&mut references, &sources, &instance, &mut losses);
    assert!(!references[0].owned_poses[0].superseded);
    assert!(losses.is_empty());
}

#[test]
fn superseded_carrier_names_preserve_the_count_at_root_and_with_equal_poses() {
    use super::super::super::{superseded_carriers, without_superseded};

    let old = chained(12, &[9300], 20.0);
    let kept = chained(11, &[9222], 20.0);
    let reference = with_owned(
        Vec::new(),
        vec![
            old.clone(),
            kept.clone(),
            old,
            kept,
            chained(13, &[9400], 20.0),
        ],
    );
    for (owners, expected) in [
        (vec![vec![9222]], vec![12, 12, 13]),
        (Vec::new(), vec![12, 11, 12, 11, 13]),
        (vec![vec![9222], vec![9300]], vec![13]),
        (vec![vec![9222], vec![9300], vec![9400]], Vec::new()),
    ] {
        let current = without_superseded(&reference, || owners.clone());
        let removed = reference.owned_poses.len() - current.owned_poses.len();
        for at_root in [false, true] {
            let carriers =
                superseded_carriers(&reference.owned_poses, &current.owned_poses, at_root)
                    .collect::<Vec<_>>();
            let old_count = match removed {
                0 => 0,
                removed if at_root => removed - 1,
                removed => removed,
            };
            assert_eq!(carriers.len(), old_count);
            assert_eq!(
                carriers,
                expected
                    .iter()
                    .copied()
                    .skip(usize::from(at_root))
                    .collect::<Vec<_>>()
            );
        }
    }
}
