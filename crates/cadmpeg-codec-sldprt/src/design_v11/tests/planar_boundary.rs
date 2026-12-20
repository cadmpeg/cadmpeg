// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::{Feature, FeatureOperation as Operation};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::surface::PatchBounds;
use cadmpeg_ir::design::selection::Picks;

use super::dressup::dressed;
use super::noted;
use crate::loss::SldprtLossCode;
use crate::records::{
    FeatureInputComponentPathEntry, FeatureInputEdgeSelection, FeatureInputLane,
    FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind,
};
use crate::test_support::hops::EdgeLane;

/// The two defining component paths of a planar surface, on the entities 4 and
/// 9.
fn defining_paths(lane: &mut FeatureInputLane, record: &str) {
    for (ordinal, local_id) in [(0u32, 4u32), (1, 9)] {
        lane.surface_selections.push(FeatureInputSurfaceSelection {
            id: format!("face-{ordinal}"),
            parent: "lane".into(),
            ordinal,
            offset: u64::from(ordinal),
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: record.into(),
            producer_feature_refs: Vec::new(),
            terminal_feature_ref: None,
            components: vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(local_id),
            }],
        });
    }
}

/// The edge selection of a planar surface, on the edge 4.
fn stored_edge(lane: &mut FeatureInputLane, record: &str) {
    lane.edge_selections.push(FeatureInputEdgeSelection {
        id: "edge-0".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        object_name_ref: "name".into(),
        feature_ref: record.into(),
        local_edge_ids: vec![4],
        components: Vec::new(),
        references: Vec::new(),
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: None,
        mark_reference: false,
    });
}

/// The boundary of the patch `feature` names, each pick by the last segment of
/// its native path.
fn boundary(feature: &Feature) -> Vec<String> {
    let Operation::Patch(patch) = &feature.definition.operation else {
        panic!("expected patch")
    };
    let PatchBounds::Loops { outer, .. } = &patch.bounds else {
        panic!("expected loops")
    };
    let [edge] = outer.as_slice() else {
        panic!("one boundary")
    };
    let Picks::Named(picks) = &edge.curve.picks else {
        panic!("the boundary is named")
    };
    picks
        .as_slice()
        .iter()
        .map(
            |pick| match &pick.native.as_ref().expect("a native name").value {
                NativeNameValue::Text(path) => path.as_str().rsplit(':').next().unwrap().to_owned(),
                other => panic!("text path, got {other:?}"),
            },
        )
        .collect()
}

#[test]
fn a_planar_surface_binds_the_two_face_paths_it_stores() {
    dressed(
        ("Feature", "moPlanarSurface_c"),
        &[],
        |record| {
            let mut lane = EdgeLane::new().lane();
            defining_paths(&mut lane, record);
            vec![lane]
        },
        |feature, _, typed| {
            assert_eq!(boundary(feature), ["4", "9"]);
            let unread = noted(&typed.operations, SldprtLossCode::DesignOperandUnread);
            assert!(unread
                .is_none_or(|note| { !note.message.contains("the boundary of a planar surface") }));
            let charge = noted(
                &typed.operations,
                SldprtLossCode::DesignPlanarBoundaryDefiningPaths,
            )
            .expect("the boundary pair is charged");
            assert!(charge.message.contains(feature.id.as_str()));
            assert_eq!(feature.name.as_deref(), Some("Edge1"));
        },
    );
}

#[test]
fn a_planar_surface_whose_record_states_edges_takes_them_as_its_boundary() {
    dressed(
        ("Feature", "moPlanarSurface_c"),
        &[],
        |record| {
            let mut lane = EdgeLane::new().lane();
            defining_paths(&mut lane, record);
            stored_edge(&mut lane, record);
            vec![lane]
        },
        |feature, _, typed| {
            assert_eq!(boundary(feature), ["4"]);
            assert!(noted(
                &typed.operations,
                SldprtLossCode::DesignPlanarBoundaryDefiningPaths
            )
            .is_none());
        },
    );
}
