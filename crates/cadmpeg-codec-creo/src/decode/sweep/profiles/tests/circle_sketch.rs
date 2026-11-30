// SPDX-License-Identifier: Apache-2.0
use super::{
    carriers, entity, forward, section, Point2, SectionGeometry, SketchEntityId, SketchId,
};

fn fixture() -> (crate::decode::source_carriers::SourceUnitCarriers, SketchId) {
    let sketch_id = SketchId::mint("creo:model:sketch#73").expect("sketch ID");
    let entity_id = SketchEntityId::mint("creo:featdefs:sketch_entity#73:1").expect("entity ID");
    let geometry = SectionGeometry::circle(
        Point2::new(1.0, 0.0),
        cadmpeg_ir::scalar::Length::new(2.0).expect("radius"),
    )
    .expect("circle");
    let carriers = carriers(section(
        &sketch_id,
        vec![entity(&entity_id, geometry)],
        vec![vec![forward(&entity_id)]],
    ));
    (carriers, sketch_id)
}

#[test]
fn closed_circle_sketch_resolves_one_profile() {
    let (carriers, sketch_id) = fixture();
    let profiles = crate::decode::with_service_context(|ctx| {
        super::super::resolved_sketch_profiles(ctx, &carriers, &sketch_id, 1)
    })
    .expect("resolved profiles");
    assert_eq!(profiles.expect("closed circle").len(), 1);
}

#[test]
fn closed_circle_sketch_projects_connected_vertices() {
    let (carriers, sketch_id) = fixture();
    let profiles = crate::decode::with_service_context(|ctx| {
        super::super::connected_sketch_profile_vertices(ctx, &carriers, &sketch_id)
            .map(Iterator::collect::<Vec<_>>)
    })
    .expect("connected profile vertices");
    assert_eq!(profiles, vec![(0, vec![[3.0, 0.0]])]);
}
