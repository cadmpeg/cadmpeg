// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a Join whose participant bodies include a separate
//! New Body block.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{bodies_after, history_graph, rows, wire};
use crate::F3dCodec;

/// The final body count and the history-only flag of each body-map pair.
fn bodies(bytes: &[u8]) -> (usize, Vec<bool>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let mut history_only = native
        .design_body_bindings
        .iter()
        .map(|binding| binding.history_only)
        .collect::<Vec<_>>();
    history_only.sort_unstable();
    (result.ir().geometry.bodies.len(), history_only)
}

type StateCounts = Vec<(String, usize)>;

/// The count of the bodies after each Extrude and Mirror, in timeline order.
fn state_bodies(bytes: &[u8]) -> (StateCounts, StateCounts) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let native = crate::test_support::native_fixture::f3d_native(result.ir());
    let scopes = &native.design_parameter_scopes;
    let timelines = &native.design_feature_timelines;
    let mut projected = crate::test_support::with_decode_context(|ctx| {
        crate::design::feature_project::project_parameter_design_with_edge_identities(
            ctx,
            &crate::design::feature_project::ProjectInputs {
                native: &native.design_parameters,
                owners: &native.design_parameter_owners,
                scopes,
                timelines,
                construction_groups: &native.design_construction_operand_groups,
                entity_selection_operands: &native.design_entity_selection_operands,
                face_operands: &native.design_face_operands,
                placements: &native.design_sketch_placements,
                body_bindings: &native.design_body_bindings,
                ..Default::default()
            },
        )
        .unwrap()
    });
    let producers = crate::design::stored_results::read(
        scopes,
        timelines,
        &crate::design::features::ordinals(scopes, timelines),
        &native.design_body_bindings,
    );
    let graph = history_graph(&native);
    let scope_histories = scopes
        .iter()
        .filter_map(|scope| {
            graph
                .history_id(scope)
                .map(|history| (scope.id.clone(), history.to_owned()))
        })
        .collect();
    let mut histories = crate::test_support::zip_fixture::with_scan(bytes, |scan| {
        crate::test_support::with_decode_context(|ctx| {
            let mut remaining = u64::MAX;
            crate::container::history_breps(scan)
                .map(|brep| {
                    let width = brep
                        .kernel
                        .as_ref()
                        .and_then(crate::container::KernelFraming::asm_header)
                        .map_or(cadmpeg_asm::kernel_header::RefWidth::Eight, |header| {
                            header.width
                        });
                    crate::history::decode(
                        ctx,
                        scan.entry_bytes(&brep.name).unwrap(),
                        &brep.name,
                        width,
                        &mut remaining,
                        &cadmpeg_core::decode::WorkBudget::new(
                            crate::history::binding::MAX_HISTORY_BINDING_WORK,
                        ),
                    )
                    .unwrap()
                    .expect("history")
                })
                .collect::<Vec<_>>()
        })
    });
    crate::history::feature_outputs::bind_feature_outputs(
        &mut projected.features,
        &producers,
        scopes,
        &mut histories,
        &result.ir().geometry.bodies,
        &scope_histories,
        None,
    )
    .unwrap();
    let mut features = projected.features.iter().collect::<Vec<_>>();
    features.sort_by_key(|feature| feature.ordinal);
    let centers = features
        .into_iter()
        .filter_map(|feature| {
            let name = feature.name.clone()?;
            let ordinal = name
                .strip_prefix("Extrude")
                .or_else(|| name.strip_prefix("Mirror"))?;
            if ordinal.is_empty() || !ordinal.bytes().all(|byte| byte.is_ascii_digit()) {
                return None;
            }
            let count = feature
                .source_properties
                .iter()
                .find(|(key, _)| key.as_str() == "body_centers")
                .map_or(0, |(_, centers)| centers.split(';').count());
            Some((name, count))
        })
        .collect();
    let ir = wire(result.ir());
    let [timeline] = rows(&ir["design"]["containers"]) else {
        panic!("one timeline");
    };
    let stated = rows(&timeline["value"]["members"])
        .iter()
        .filter_map(|member| {
            let feature = rows(&ir["design"]["features"])
                .iter()
                .find(|feature| feature["id"] == member["value"])?;
            let kind = feature["definition"]["operation"]["kind"].as_str()?;
            ["extrude", "pattern"].contains(&kind).then(|| {
                let name = feature["name"].as_str().expect("name").to_owned();
                (name, bodies_after(&ir, feature).len())
            })
        })
        .collect();
    (centers, stated)
}

fn counts(expected: &[(&str, usize)]) -> Vec<(String, usize)> {
    expected
        .iter()
        .map(|(name, count)| ((*name).to_owned(), *count))
        .collect()
}

#[test]
fn a_plate_and_a_touching_block_are_two_bodies() {
    // Fusion: Plate and Block, two New Body extrudes; 2 bodies.
    let decoded = bodies(include_bytes!(
        "../../../../corpus/f3d/join_absorbs_new_body_base.f3d"
    ));
    assert_eq!(decoded, (2, vec![false, false]));
}

#[test]
fn a_join_with_default_participants_merges_the_block_into_the_plate() {
    // Fusion: Extrude3 joins a boss that overlaps the Block and sits on the
    // Plate; its participants are all bodies. 1 body; Extrude2.bodies is empty.
    let decoded = bodies(include_bytes!(
        "../../../../corpus/f3d/join_absorbs_new_body.f3d"
    ));
    assert_eq!(decoded, (1, vec![false, true]));
}

#[test]
fn a_join_whose_participant_is_the_plate_keeps_the_block() {
    // Fusion: the same Join with participants [Plate]; 2 bodies.
    let decoded = bodies(include_bytes!(
        "../../../../corpus/f3d/join_absorbs_new_body_control.f3d"
    ));
    assert_eq!(decoded, (2, vec![false, false]));
}

#[test]
fn a_feature_mirror_of_the_block_and_the_join_adds_no_body() {
    // Fusion: the default-participant Join, then a feature Mirror of Extrude2
    // and Extrude3; 1 body, and Mirror1.bodies is [Plate].
    let decoded = bodies(include_bytes!(
        "../../../../corpus/f3d/join_absorbs_new_body_mirror.f3d"
    ));
    assert_eq!(decoded, (1, vec![false, true]));
}

#[test]
fn each_state_lists_the_bodies_that_fusion_reports() {
    // Fusion: the plate, then the block, are New Body extrudes; the Join merges
    // the block into the plate unless its participants are the plate alone;
    // the feature Mirror adds no body.
    for (bytes, expected) in [
        (
            &include_bytes!("../../../../corpus/f3d/join_absorbs_new_body_base.f3d")[..],
            counts(&[("Extrude1", 1), ("Extrude2", 2)]),
        ),
        (
            &include_bytes!("../../../../corpus/f3d/join_absorbs_new_body.f3d")[..],
            counts(&[("Extrude1", 1), ("Extrude2", 2), ("Extrude3", 1)]),
        ),
        (
            &include_bytes!("../../../../corpus/f3d/join_absorbs_new_body_control.f3d")[..],
            counts(&[("Extrude1", 1), ("Extrude2", 2), ("Extrude3", 2)]),
        ),
        (
            &include_bytes!("../../../../corpus/f3d/join_absorbs_new_body_mirror.f3d")[..],
            counts(&[
                ("Extrude1", 1),
                ("Extrude2", 2),
                ("Extrude3", 1),
                ("Mirror1", 1),
            ]),
        ),
    ] {
        let (centers, stated) = state_bodies(bytes);
        assert_eq!(centers, expected);
        assert_eq!(stated, expected);
    }
}
