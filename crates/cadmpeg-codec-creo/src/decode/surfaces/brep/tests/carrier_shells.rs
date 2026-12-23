// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use crate::topology::{HalfEdgeId, Side};

fn loop_on(face: u32, curves: &[(u32, Side)]) -> crate::topology::Loop {
    crate::test_support::closed_loop(
        std::num::NonZeroU32::new(face),
        curves
            .iter()
            .map(|(curve_id, side)| HalfEdgeId {
                curve_id: *curve_id,
                side: *side,
            })
            .collect(),
    )
}

#[test]
fn carrier_only_shells_are_left_native_and_their_curves_excluded() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::container::Layout::Nd;
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 1,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
    let namespaces = super::super::NativeSurfaceNamespaces::new(&scan);

    let body_loop = loop_on(1, &[(10, Side::Zero), (11, Side::Zero)]);
    let carrier_companion = loop_on(3, &[(11, Side::One), (12, Side::One)]);
    let carrier_a = loop_on(2, &[(20, Side::Zero), (21, Side::Zero)]);
    let carrier_b = loop_on(4, &[(20, Side::One), (22, Side::One)]);
    let mut eligible_faces = BTreeMap::from([
        (1, vec![&body_loop]),
        (2, vec![&carrier_a]),
        (3, vec![&carrier_companion]),
        (4, vec![&carrier_b]),
    ]);
    let mut face_regions = BTreeMap::from([(2, vec![vec![&carrier_a]])]);
    let edge_vertices = BTreeMap::from([(10, [1, 2]), (11, [2, 3]), (20, [4, 5])]);
    let mut losses = Vec::new();

    let removed = super::super::exclude_carrier_only_shells(
        &namespaces,
        &mut eligible_faces,
        &mut face_regions,
        &edge_vertices,
        &mut losses,
    );

    assert_eq!(eligible_faces.keys().copied().collect::<Vec<_>>(), [1, 3]);
    assert!(face_regions.is_empty());
    assert!(removed.is_superset(&BTreeSet::from([20, 21, 22])));
    assert!(!removed.contains(&10) && !removed.contains(&11));
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .all(|loss| loss.code == crate::loss::CreoLossCode::TopologyNonBodyComponent.kind()));
}
