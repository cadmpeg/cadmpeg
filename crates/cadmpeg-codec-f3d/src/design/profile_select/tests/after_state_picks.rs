// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis, AsmHistoricalEdge,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane, AsmHistoricalPoint,
    AsmHistoricalRelation, AsmHistoricalTopology,
};
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use std::collections::HashMap;

pub(super) fn rectangle_cap(
    topology: &mut AsmHistoricalTopology,
    base: i64,
    left: f64,
    right: f64,
) {
    let corners = [(left, 0.0), (right, 0.0), (right, 3.0), (left, 3.0)];
    topology.faces.push(base);
    topology.face_surfaces.push(AsmHistoricalCarrierBinding {
        entity: base,
        carrier: base + 1,
    });
    topology.surface_planes.push(AsmHistoricalPlane {
        surface: base + 1,
        origin: Point3::new(0.0, 0.0, 1.0),
        normal: Vector3::new(0.0, 0.0, 1.0),
    });
    topology.face_loops.push(AsmHistoricalRelation {
        owner_ref: base,
        member_refs: vec![base + 2],
    });
    topology.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: base + 2,
        member_refs: (0..4).map(|i| base + 10 + i).collect(),
    });
    for i in 0..4 {
        let next = (i + 1) % 4;
        let (start, end) = (corners[i], corners[next]);
        let i = i64::try_from(i).unwrap();
        let next = i64::try_from(next).unwrap();
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge: base + 10 + i,
            owner_loop: base + 2,
            edge: base + 20 + i,
            next: base + 10 + next,
            previous: base + 10 + (i + 3) % 4,
            radial_next: 0,
        });
        topology.edge_vertices.push(AsmHistoricalEdge {
            edge: base + 20 + i,
            start_vertex: base + 30 + i,
            end_vertex: base + 30 + next,
        });
        topology.vertex_points.push(AsmHistoricalCarrierBinding {
            entity: base + 30 + i,
            carrier: base + 40 + i,
        });
        topology.point_positions.push(AsmHistoricalPoint {
            point: base + 40 + i,
            position: Point3::new(start.0, start.1, 1.0),
        });
        topology
            .edge_curves
            .push(AsmHistoricalOptionalCarrierBinding {
                entity: base + 20 + i,
                carrier: Some(base + 50 + i),
            });
        topology.curve_axes.push(AsmHistoricalCurveAxis {
            curve: base + 50 + i,
            origin: Point3::new(start.0, start.1, 1.0),
            direction: Vector3::new(end.0 - start.0, end.1 - start.1, 0.0),
        });
    }
}

fn bind_cap_pick(
    ambiguous: bool,
    resolved: bool,
    text_record_index: Option<u32>,
) -> (ProfileRef, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let id = SketchId::mint("synthetic:test:sketch#cap-pick").unwrap();
    let corners = [(0.0, 0.0), (4.0, 0.0), (4.0, 3.0), (0.0, 3.0)];
    let mut entities = Vec::new();
    for i in 0..4 {
        let (start, end) = (corners[i], corners[(i + 1) % 4]);
        entities.push(SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:curve#{i}")).unwrap(),
            id.clone(),
            SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap(),
        ));
    }
    let boundary = entities
        .iter()
        .map(|entity| SketchEntityUse {
            entity: entity.id().clone(),
            reversed: false,
        })
        .collect();
    entities.push(SketchEntity::new(
        SketchEntityId::mint("synthetic:test:curve#divider").unwrap(),
        id.clone(),
        SketchGeometry::line(Point2::new(2.0, 0.0), Point2::new(2.0, 3.0)).unwrap(),
    ));
    let sketches = [Sketch {
        id: id.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: vec![boundary],
        native_ref: None,
    }];
    let payload = text_record_index.map(|record| DesignExtrudeScope {
        extrude_profile: Some(
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "scope_reference_ordinal": 0,
                "record_index": 100,
                "byte_offset": 10,
                "class_tag": "301",
                "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
                "asset_id_offset": 20,
                "entity_id": "0_42",
                "entity_suffix": 42,
                "entity_reference_offset": 100,
                "text_record_index": record,
                "paired_class_tag": "259",
                "paired_byte_offset": 200
            }))
            .unwrap(),
        ),
        ..DesignExtrudeScope::default()
    });
    let mut scope = DesignParameterScope::empty(
        "synthetic:test:scope#cap-pick",
        DesignScopePayload::Extrude(payload),
        7,
    );
    scope
        .try_edit(|draft| {
            draft.frame_length = 124;
            draft.paired_byte_offset = 124;
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.previous_history_state_id_offset = Some(78);
        })
        .unwrap();
    let initial = if resolved {
        PlanarProfileRef::sketch_regions(id, vec![SketchProfileRegion::loops(0, vec![]).unwrap()])
            .unwrap()
    } else {
        PlanarProfileRef::sketch_selection(id, vec![scope.id.clone()]).unwrap()
    };
    let mut extrusion =
        crate::test_support::extrusion::new_body(&scope, ProfileRef::Planar(initial));
    let mut topology = AsmHistoricalTopology::default();
    rectangle_cap(&mut topology, 100, 0.0, 2.0);
    if ambiguous {
        rectangle_cap(&mut topology, 200, 2.0, 4.0);
    }
    let mut state = crate::test_support::history::linked_state(2, None);
    state.1 = Some(topology);
    let histories = [crate::test_support::history::history(
        "synthetic:test:history".into(),
        0,
        None,
        false,
        vec![state],
    )];
    let work = ProfileGeometryWork::new();
    crate::test_support::with_decode_context(|ctx| {
        let losses = super::super::bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &super::super::ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &sketches,
                curve_resolution: &super::super::SketchCurveSelectionResolution {
                    groups: &[],
                    operands: &[],
                    profile_curves: &[],
                    placements: &[],
                    curve_identities: &[],
                    sketches: &sketches,
                    sketch_entities: &entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &histories,
                    scope_histories: &HashMap::new(),
                    linear_tolerance: 1e-6,
                    angular_tolerance: 1e-9,
                    profile_work: &work,
                    ctx,
                },
            },
        )
        .unwrap();
        (extrusion.profile, losses)
    })
}

#[test]
fn after_state_cap_resolves_native_pick_with_known_sketch() {
    let (profile, losses) = bind_cap_pick(false, false, None);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
        panic!("the unique cap must select its bounded sketch region");
    };
    assert_eq!(regions.len(), 1);
    let SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    } = &regions[0]
    else {
        panic!("the cap cuts the outer sketch curves at the divider");
    };
    assert_eq!(outer_boundary.len(), 4);
    assert!(hole_boundaries.is_empty());
    assert_eq!(
        outer_boundary
            .iter()
            .filter(|usage| {
                let [start, end] = usage.parameter_range.endpoints();
                ((end - start).abs() - 0.5).abs() <= 1e-6
            })
            .count(),
        2
    );
    for code in [
        crate::loss::F3dLossCode::FeatureProfileArrangementRegionAssumed,
        crate::loss::F3dLossCode::FeatureProfileAfterStateCapAssumed,
    ] {
        assert!(losses.iter().any(|loss| loss.code == code.kind()));
    }
}

#[test]
fn after_state_caps_keep_ambiguous_native_pick_with_known_sketch() {
    let (profile, _) = bind_cap_pick(true, false, None);
    assert!(matches!(
        profile,
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
}

#[test]
fn after_state_cap_preserves_resolved_profile() {
    let (profile, losses) = bind_cap_pick(false, true, None);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
        panic!("the stored region must remain resolved");
    };
    assert_eq!(
        regions.as_slice(),
        [SketchProfileRegion::loops(0, vec![]).unwrap()]
    );
    assert!(!losses.iter().any(
        |loss| loss.code == crate::loss::F3dLossCode::FeatureProfileAfterStateCapAssumed.kind()
    ));
}

#[test]
fn after_state_cap_does_not_replace_a_text_pick() {
    let (profile, losses) = bind_cap_pick(false, false, Some(900));
    assert!(matches!(
        profile,
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
    assert!(!losses.iter().any(
        |loss| loss.code == crate::loss::F3dLossCode::FeatureProfileAfterStateCapAssumed.kind()
    ));
}
