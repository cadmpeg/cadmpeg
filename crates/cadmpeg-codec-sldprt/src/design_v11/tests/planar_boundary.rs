// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::surface::PatchBounds;
use cadmpeg_ir::design::selection::Picks;

use super::dressup::dressed;
use super::noted;
use crate::loss::SldprtLossCode;
use crate::records::{
    FeatureInputComponentPathEntry, FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind,
};
use crate::test_support::hops::EdgeLane;

#[test]
fn a_planar_surface_binds_the_two_face_paths_it_stores() {
    dressed(
        ("Feature", "moPlanarSurface_c"),
        &[],
        |record| {
            let mut lane = EdgeLane::new().lane();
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
            vec![lane]
        },
        |feature, _, typed| {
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
                panic!("the two stored paths are the boundary")
            };
            let ids = picks
                .as_slice()
                .iter()
                .map(|pick| match &pick.native.as_ref().unwrap().value {
                    NativeNameValue::Text(path) => path.as_str().rsplit(':').next().unwrap(),
                    other => panic!("text path, got {other:?}"),
                })
                .collect::<Vec<_>>();
            assert_eq!(ids, ["4", "9"]);
            let note = noted(&typed.operations, SldprtLossCode::DesignOperandUnread);
            assert!(note
                .is_none_or(|note| { !note.message.contains("the boundary of a planar surface") }));
            assert_eq!(feature.name.as_deref(), Some("Edge1"));
        },
    );
}
