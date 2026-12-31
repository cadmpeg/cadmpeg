// SPDX-License-Identifier: Apache-2.0
//! A cap whose inner edge is a cylinder of the body before the Extrude.

use super::resolution_rules::{
    append_cylinder_face, circle_entity, cylinder_face_topology, history_with_topologies,
    make_sketch, walk_selection_with_losses,
};
use crate::design::profile_select::ResolvedProfileSelection;
use crate::design::profiles::SketchProfileRegion;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::history_records::{AsmHistoricalPlane, AsmHistoricalTopology};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

fn append_annular_cap(topology: &mut AsmHistoricalTopology, base: i64, inner: f64, outer: f64) {
    let hole = base + 100;
    append_cylinder_face(topology, base, outer, 0.0);
    append_cylinder_face(topology, hole, inner, 0.0);
    let (face, surface) = (base + 10, base + 50);
    topology.faces.retain(|kept| *kept != hole + 10);
    topology.surfaces.retain(|kept| *kept != hole + 50);
    topology
        .face_loops
        .retain(|relation| relation.owner_ref != hole + 10);
    topology
        .face_loops
        .iter_mut()
        .find(|relation| relation.owner_ref == face)
        .unwrap()
        .member_refs
        .push(hole + 11);
    topology
        .face_surfaces
        .retain(|binding| binding.entity != hole + 10);
    topology
        .surface_cylinders
        .retain(|cylinder| ![surface, hole + 50].contains(&cylinder.surface));
    topology.surface_planes.push(AsmHistoricalPlane {
        surface,
        origin: Point3::new(0.0, 0.0, 0.0),
        normal: Vector3::new(0.0, 0.0, 1.0),
    });
}

#[test]
fn a_cap_that_a_body_cylinder_bounds_takes_each_ring_with_a_loss() {
    let id = "f3d:model:sketch#rings";
    let sketch_id = SketchId::mint(id).unwrap();
    let circles = [("body", 1.0), ("middle", 2.0), ("outer", 3.0)]
        .map(|(name, radius)| circle_entity(&sketch_id, name, Point2::new(0.0, 0.0), radius));
    let sketch = make_sketch(
        id,
        circles
            .iter()
            .map(|circle| vec![circle.id().clone()])
            .collect(),
    );
    let body = cylinder_face_topology(0, 1.0, 0.0);
    let mut extruded = body.clone();
    append_cylinder_face(&mut extruded, 100, 3.0, 3.0);
    append_annular_cap(&mut extruded, 200, 1.0, 3.0);
    let history = history_with_topologies(&[body, extruded.clone()]);
    let (selection, losses) = walk_selection_with_losses(&sketch, &circles, &history, 1, 0);
    let Some(ResolvedProfileSelection::Regions(regions)) = selection else {
        panic!("ring regions: {selection:?}");
    };
    let rings = regions
        .iter()
        .map(|region| {
            let SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } = region
            else {
                panic!("a trimmed ring: {region:?}");
            };
            (
                &outer_boundary[0].entity,
                hole_boundaries
                    .iter()
                    .map(|hole| &hole[0].entity)
                    .collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rings,
        [
            (circles[1].id(), vec![circles[0].id()]),
            (circles[2].id(), vec![circles[1].id()]),
        ]
    );
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileBodyCircleRingsAssumed.kind()
    );

    let history = history_with_topologies(&[AsmHistoricalTopology::default(), extruded]);
    let (_, losses) = walk_selection_with_losses(&sketch, &circles, &history, 1, 0);
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::FeatureProfileBodyCircleRingsAssumed.kind()));
}

#[test]
fn a_preceding_cylinder_at_another_center_does_not_match_the_ring() {
    let id = "f3d:model:sketch#rings_offcenter";
    let sketch_id = SketchId::mint(id).unwrap();
    let circles = [("body", 1.0), ("middle", 2.0), ("outer", 3.0)]
        .map(|(name, radius)| circle_entity(&sketch_id, name, Point2::new(0.0, 0.0), radius));
    let sketch = make_sketch(
        id,
        circles
            .iter()
            .map(|circle| vec![circle.id().clone()])
            .collect(),
    );
    let mut body = cylinder_face_topology(0, 1.0, 0.0);
    for cylinder in &mut body.surface_cylinders {
        cylinder.origin.x = 10.0;
    }
    let mut extruded = AsmHistoricalTopology::default();
    append_cylinder_face(&mut extruded, 100, 3.0, 3.0);
    append_annular_cap(&mut extruded, 200, 1.0, 3.0);
    let history = history_with_topologies(&[body, extruded]);
    let (_, losses) = walk_selection_with_losses(&sketch, &circles, &history, 1, 0);
    assert!(losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::FeatureProfileBodyCircleRingsAssumed.kind()));
}
