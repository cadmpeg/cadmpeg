// SPDX-License-Identifier: Apache-2.0

use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchGeometry};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
const EPS_TRANSITION_PROFILE: f64 = 1.0e-6;

#[test]
fn transition_profile_prefers_consistent_side_loops_and_combines_cap_boundaries() {
    use crate::design::profiles::SketchProfileRegion;

    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let mut profiles = Vec::new();
    let mut entities = Vec::new();
    for (profile_index, corners) in [
        [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0], [0.0, 4.0]],
        [[6.0, 0.0], [8.0, 0.0], [8.0, 2.0], [6.0, 2.0]],
        [[1.0, 1.0], [2.0, 1.0], [2.0, 2.0], [1.0, 2.0]],
        [[3.0, 1.0], [5.0, 1.0], [5.0, 3.0], [3.0, 3.0]],
    ]
    .into_iter()
    .enumerate()
    {
        let mut profile = Vec::new();
        for edge_index in 0..corners.len() {
            let id = SketchEntityId::mint(format!(
                "synthetic:test:id#profile-{profile_index}-edge-{edge_index}"
            ))
            .unwrap();
            profile.push(SketchEntityUse {
                entity: id.clone(),
                reversed: false,
            });
            let [start_u, start_v] = corners[edge_index];
            let [end_u, end_v] = corners[(edge_index + 1) % corners.len()];
            entities.push(SketchEntity::new(
                id,
                sketch_id.clone(),
                SketchGeometry::line(Point2::new(start_u, start_v), Point2::new(end_u, end_v))
                    .unwrap(),
            ));
        }
        profiles.push(profile);
    }
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles,
        native_ref: None,
    };
    let transition_selection_with_losses =
        |selections: Vec<Option<crate::design::profile_select::ResolvedProfileSelection>>| {
            let work = crate::design::geometry::ProfileGeometryWork::new();
            let result = crate::test_support::with_decode_context(|decode_ctx| {
                crate::design::profile_select::transition_inserted_profile_selection(
                    &sketch,
                    &entities,
                    EPS_TRANSITION_PROFILE,
                    selections,
                    &work,
                    decode_ctx,
                )
            })
            .unwrap();
            (result, work.losses())
        };
    let transition_selection = |selections: Vec<
        Option<crate::design::profile_select::ResolvedProfileSelection>,
    >| { transition_selection_with_losses(selections).0 };

    assert_eq!(
        crate::design::profile_select::unique_resolved_selection([Some(3), Some(3), Some(3)]),
        Some(3)
    );
    assert_eq!(
        crate::design::profile_select::unique_resolved_selection([Some(3), None, Some(3)]),
        Some(3)
    );
    assert_eq!(
        crate::design::profile_select::unique_resolved_selection([Some(3), Some(4)]),
        None
    );
    assert_eq!(
        crate::design::profile_select::unique_resolved_selection(std::iter::empty::<Option<u32>>()),
        None
    );
    assert_eq!(
        crate::design::profile_select::unique_resolved_selection([None::<u32>, None]),
        None
    );
    let region = crate::design::profile_select::ResolvedProfileSelection::Regions(vec![
        SketchProfileRegion::loops(0, vec![1]).unwrap(),
    ]);
    let (resolved_outer_and_hole, outer_losses) = transition_selection_with_losses(vec![
        Some(region.clone()),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![1])),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0, 1])),
    ]);
    assert_eq!(resolved_outer_and_hole, Some(region.clone()));
    assert!(outer_losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureProfileRegionHoleInferred.kind()
    }));

    let (resolved_region_and_both_loops, both_loops_losses) =
        transition_selection_with_losses(vec![
            Some(region.clone()),
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0, 1])),
        ]);
    assert_eq!(resolved_region_and_both_loops, Some(region.clone()));
    assert!(both_loops_losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureProfileRegionHoleInferred.kind()
    }));

    let (resolved_outer_only, outer_only_losses) = transition_selection_with_losses(vec![
        Some(region.clone()),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0])),
    ]);
    assert_eq!(resolved_outer_only, Some(region.clone()));
    assert!(outer_only_losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureProfileRegionHoleInferred.kind()
    }));

    let (resolved_hole_only, hole_losses) = transition_selection_with_losses(vec![
        Some(region.clone()),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![1])),
    ]);
    assert_eq!(
        resolved_hole_only,
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![1]))
    );
    assert!(hole_losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::FeatureProfileHoleBoundaryInferred.kind()
    }));
    assert_eq!(
        transition_selection(vec![
            Some(region.clone()),
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![2])),
        ]),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![2]))
    );
    assert_eq!(
        transition_selection(vec![
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![1])),
            Some(crate::design::profile_select::ResolvedProfileSelection::Regions(Vec::new())),
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![1])),
        ]),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![1]))
    );
    assert_eq!(
        transition_selection(vec![Some(region)]),
        Some(
            crate::design::profile_select::ResolvedProfileSelection::Regions(vec![
                SketchProfileRegion::loops(0, vec![1],).unwrap(),
            ])
        )
    );
    assert_eq!(
        transition_selection(vec![
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0])),
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![1])),
            None,
        ]),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0, 1]))
    );
    assert_eq!(
        transition_selection(vec![
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0])),
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![2])),
        ]),
        None
    );
    assert_eq!(
        transition_selection(vec![
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0])),
            Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![3])),
        ]),
        None
    );
    assert_eq!(transition_selection(vec![None]), None);
}
