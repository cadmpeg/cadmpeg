// SPDX-License-Identifier: Apache-2.0

use super::{
    evaluated_sweep_body_kind, evaluated_sweep_output_bodies, FeatureOutputIndex, TopologyOwners,
};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, CoedgeId, EdgeId, FaceId, LoopId, RegionId, ShellId, SurfaceId};
use cadmpeg_ir::topology::{Body, BodyKind, Coedge, Face, Loop as IrLoop, Region, Sense, Shell};
use std::collections::BTreeMap;

use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{Operand, Operation, Thicken};
use crate::decode::source_carriers::SourceUnitCarriers;

#[test]
fn section_feature_lookups_keep_unique_source_selection() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(crate::feature::rows::FeatureRow {
        feature_id: 40,
        root_schema_class: Some(crate::feature::schema::SchemaClass::Section),
        stream_offset: 0,
        body: vec![0; 8].try_into().expect("row body"),
        body_offset: 0,
        offset: 0,
    });
    scan.features
        .definitions
        .push(crate::feature::definitions::FeatureDefinition {
            identity: crate::feature::definitions::DefinitionIdentity::Parsed {
                schema_id: std::num::NonZeroU32::new(17),
                owner_feature_id: Some(40),
            },
            body: Vec::new(),
            parameter_frames: Vec::new(),
            outlines: Vec::new(),
            variables: None,
            segments: None,
            trim_entities: None,
            trim_vertices: None,
            order_table: None,
            section_3d: None,
            dimensions: None,
            relations: None,
            saved_section: None,
            offset: 4,
        });
    assert_eq!(super::owned_section_feature_id(&scan, 17), Some(40));
    assert_eq!(
        super::section_definition_for_history_feature(&scan, 40).map(|value| value.offset),
        Some(4)
    );
    scan.features
        .definitions
        .push(scan.features.definitions[0].clone());
    assert_eq!(super::owned_section_feature_id(&scan, 17), None);
    assert!(super::section_definition_for_history_feature(&scan, 40).is_none());
}

#[test]
fn generated_edge_outputs_follow_producer_history_before_ir_feature_insertion() {
    let feature_row = |feature_id| crate::feature::rows::FeatureRow {
        feature_id,
        root_schema_class: None,
        stream_offset: 0,
        body: vec![0; 2].try_into().expect("row body"),
        body_offset: 0,
        offset: 0,
    };
    let curve_row = |id, feature_id| crate::curve::CurveTopologyRow {
        id,
        type_byte: 8,
        feature_id,
        directions: [1, 0xf6],
        faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
        next_edges: [id, id],
        offset: 0,
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .rows
        .extend([feature_row(50), feature_row(70)]);
    scan.features.affected_ids.extend([
        crate::feature::rows::FeatureAffectedIds {
            feature_id: 10,
            kind: crate::feature::rows::AffectedIdKind::Edges,
            ids: vec![45],
            offset: 0,
        },
        crate::feature::rows::FeatureAffectedIds {
            feature_id: 50,
            kind: crate::feature::rows::AffectedIdKind::Edges,
            ids: vec![60],
            offset: 0,
        },
    ]);
    scan.curves
        .topology_rows
        .extend([curve_row(45, 50), curve_row(60, 70)]);

    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: BodyId::mint("creo:feature:extrusion#70:body".to_string()).expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });

    assert_eq!(
        FeatureOutputIndex::new(&scan, &ir)
            .output_bodies(&[], 10)
            .expect("compute the feature output bodies"),
        vec![BodyId::mint("creo:feature:extrusion#70:body".to_string()).expect("identity grammar")]
    );
}

/// A feature whose operand is a face of the result of feature 50.
fn thickened_feature() -> SourceUnitCarriers {
    let id = |id| cadmpeg_ir::design::ids::FeatureId::mint(id).expect("identity grammar");
    let mut carriers = SourceUnitCarriers::default();
    carriers
        .admit_feature(FeatureRecord::new(
            id("creo:model:feature#10"),
            Operation::Thicken(Thicken {
                faces: Operand::generated(
                    vec![(id("creo:model:feature#50"), 7)],
                    "creo:generated-face#7".to_string(),
                ),
                offset: None,
            }),
        ))
        .expect("feature admission");
    carriers
}

#[test]
fn suffix_refresh_follows_an_earlier_producers_generated_input() {
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    let body = BodyId::mint("creo:feature:extrusion#50:body".to_string()).unwrap();
    ir.geometry.bodies.push(Body {
        id: body.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let mut carriers = thickened_feature(); // 10 consumes 50.
    let mut positions = BTreeMap::new();
    assert!(!FeatureOutputIndex::index_features(
        &mut positions,
        carriers.features(),
        0
    ));
    let id = |id| cadmpeg_ir::design::ids::FeatureId::mint(id).unwrap();
    carriers
        .admit_feature(FeatureRecord::new(
            id("creo:model:feature#20"),
            Operation::Thicken(Thicken {
                faces: Operand::generated(
                    vec![(id("creo:model:feature#10"), 8)],
                    "creo:generated-face#8".to_string(),
                ),
                offset: None,
            }),
        ))
        .unwrap();
    assert!(!FeatureOutputIndex::index_features(
        &mut positions,
        carriers.features(),
        1
    ));
    let index = FeatureOutputIndex::new(&scan, &ir);
    let outputs = index
        .outputs_of_each_from(carriers.features(), &positions, 1)
        .unwrap();
    assert_eq!(outputs, vec![Some(vec![body])]);
}

#[test]
fn prior_body_tracks_suffix_updates_and_full_rebuilds() {
    let mut carriers = thickened_feature();
    let body = BodyId::mint("creo:feature:extrusion#50:body".to_string()).unwrap();
    carriers.apply_feature_outputs(0, vec![Some(vec![body.clone()])]);
    assert!(carriers.prior_body());
    carriers.apply_feature_outputs(1, vec![]);
    assert!(carriers.prior_body());
    carriers.apply_feature_outputs(0, vec![Some(vec![])]);
    assert!(!carriers.prior_body());
    carriers.features_mut()[0].outputs.push(body);
    assert!(carriers.prior_body());
}

#[test]
fn generated_face_outputs_follow_producer_history_after_feature_insertion() {
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: BodyId::mint("creo:feature:extrusion#50:body".to_string()).expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let mut carriers = thickened_feature();

    assert_eq!(
        FeatureOutputIndex::new(&scan, &ir)
            .output_bodies(carriers.features(), 10)
            .expect("compute the feature output bodies"),
        vec![BodyId::mint("creo:feature:extrusion#50:body".to_string()).expect("identity grammar")]
    );

    super::super::dependencies::reconcile_feature_links(
        &scan,
        &ir,
        &mut carriers,
        &BTreeMap::new(),
    )
    .expect("the fixture feature links reconcile");
    assert_eq!(
        carriers.features()[0].outputs,
        vec![BodyId::mint("creo:feature:extrusion#50:body".to_string()).expect("identity grammar")]
    );
}

#[test]
fn generated_result_faces_are_outputs_alongside_generated_input_bodies() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(crate::surface::SurfaceRow {
        id: 7,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: 10,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    });
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: BodyId::mint("creo:feature:extrusion#50:body".to_string()).expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.bodies.push(Body {
        id: BodyId::mint("creo:generated:result#10".to_string()).expect("identity grammar"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.regions.push(Region::new(
        RegionId::mint("creo:generated:region#10".to_string()).expect("identity grammar"),
        BodyId::mint("creo:generated:result#10".to_string()).expect("identity grammar"),
        vec![ShellId::mint("creo:generated:shell#10".to_string()).expect("identity grammar")],
    ));
    ir.geometry.shells.push(Shell::new(
        ShellId::mint("creo:generated:shell#10".to_string()).expect("identity grammar"),
        RegionId::mint("creo:generated:region#10".to_string()).expect("identity grammar"),
    ));
    ir.geometry.faces.push(Face {
        id: FaceId::mint("creo:generated:face#7".to_string()).expect("identity grammar"),
        shell: ShellId::mint("creo:generated:shell#10".to_string()).expect("identity grammar"),
        surface: SurfaceId::mint("creo:visibgeom:surface#7".to_string()).expect("identity grammar"),
        sense: cadmpeg_ir::topology::Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![LoopId::mint(
            "creo:generated:loop#7".to_string(),
        )
        .expect("identity grammar")]),
        name: None,
        color: None,
        tolerance: None,
    });
    let carriers = thickened_feature();

    assert_eq!(
        FeatureOutputIndex::new(&scan, &ir)
            .output_bodies(carriers.features(), 10)
            .expect("compute the feature output bodies"),
        vec![
            BodyId::mint("creo:generated:result#10".to_string()).expect("identity grammar"),
            BodyId::mint("creo:feature:extrusion#50:body".to_string()).expect("identity grammar"),
        ]
    );

    let mut duplicate_shell = ir.clone();
    duplicate_shell.geometry.shells.push(Shell::new(
        ShellId::mint("creo:generated:shell#10".to_string()).expect("identity grammar"),
        RegionId::mint("creo:ambiguous:region#10".to_string()).expect("identity grammar"),
    ));
    assert_eq!(
        FeatureOutputIndex::new(&scan, &duplicate_shell)
            .output_bodies(carriers.features(), 10)
            .expect("compute the feature output bodies"),
        vec![BodyId::mint("creo:feature:extrusion#50:body".to_string()).expect("identity grammar")]
    );

    let mut duplicate_region = ir.clone();
    duplicate_region.geometry.regions.push(Region::new(
        RegionId::mint("creo:generated:region#10".to_string()).expect("identity grammar"),
        BodyId::mint("creo:ambiguous:body#10".to_string()).expect("identity grammar"),
        Vec::new(),
    ));
    assert_eq!(
        FeatureOutputIndex::new(&scan, &duplicate_region)
            .output_bodies(carriers.features(), 10)
            .expect("compute the feature output bodies"),
        vec![BodyId::mint("creo:feature:extrusion#50:body".to_string()).expect("identity grammar")]
    );

    let features = [carriers.features(), carriers.features()].concat();
    assert_eq!(
        FeatureOutputIndex::new(&scan, &ir)
            .output_bodies(&features, 10)
            .expect("compute the feature output bodies"),
        vec![BodyId::mint("creo:generated:result#10".to_string()).expect("identity grammar")]
    );
}

/// Thicken features that each consume the results of the features they name.
fn consuming_features(consumers: &[(u32, &[u32])]) -> Vec<FeatureRecord> {
    let id = |id: u32| {
        cadmpeg_ir::design::ids::FeatureId::mint(format!("creo:model:feature#{id}"))
            .expect("identity grammar")
    };
    consumers
        .iter()
        .map(|(consumer, producers)| {
            FeatureRecord::new(
                id(*consumer),
                Operation::Thicken(Thicken {
                    faces: Operand::generated(
                        producers
                            .iter()
                            .map(|&producer| (id(producer), 7))
                            .collect(),
                        format!("creo:generated-face#{consumer}"),
                    ),
                    offset: None,
                }),
            )
        })
        .collect()
}

fn extrusion_body(feature_id: u32) -> Body {
    Body {
        id: BodyId::mint(format!("creo:feature:extrusion#{feature_id}:body"))
            .expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    }
}

#[test]
fn shared_producers_are_walked_once_per_query() {
    const LAYERS: u32 = 60;
    let producers = (0..LAYERS)
        .map(|layer| [2 * layer + 3, 2 * layer + 4])
        .collect::<Vec<_>>();
    let mut consumers = Vec::new();
    for (layer, next) in (0..LAYERS).zip(&producers) {
        let next = next.as_slice();
        consumers.push((2 * layer + 1, next));
        consumers.push((2 * layer + 2, next));
    }
    let features = consuming_features(&consumers);
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry.bodies.extend([
        extrusion_body(2 * LAYERS + 2),
        extrusion_body(2 * LAYERS + 1),
    ]);
    let expected = vec![
        ir.geometry.bodies[1].id.clone(),
        ir.geometry.bodies[0].id.clone(),
    ];
    assert_eq!(
        FeatureOutputIndex::new(&scan, &ir)
            .output_bodies(&features, 1)
            .expect("compute the feature output bodies"),
        expected
    );
}

#[test]
fn a_long_chain_of_consuming_features_has_the_bodies_of_each_link() {
    const LINKS: u32 = 1_000;
    let links: Vec<(u32, [u32; 1])> = (1..LINKS).map(|id| (id, [id + 1])).collect();
    let consumers: Vec<(u32, &[u32])> = links
        .iter()
        .map(|(id, consumed)| (*id, &consumed[..]))
        .collect();
    let features = consuming_features(&consumers);
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry
        .bodies
        .extend([extrusion_body(1), extrusion_body(LINKS)]);
    assert_eq!(
        FeatureOutputIndex::new(&scan, &ir)
            .output_bodies(&features, 1)
            .expect("compute the feature output bodies"),
        [extrusion_body(1).id, extrusion_body(LINKS).id]
    );
}

#[test]
fn outputs_of_a_producer_cycle_do_not_depend_on_query_order() {
    // 1 and 2 consume each other; 3 consumes both, and 2 also consumes 4.
    let features = consuming_features(&[(1, &[2]), (2, &[1, 4]), (3, &[1, 2]), (4, &[])]);
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry.bodies.extend((1..=4).map(extrusion_body));
    let index = FeatureOutputIndex::new(&scan, &ir);
    let mut positions = BTreeMap::new();
    FeatureOutputIndex::index_features(&mut positions, &features, 0);
    let outputs = index
        .outputs_of_each_from(&features, &positions, 0)
        .expect("compute the feature output bodies");
    let bodies = |ids: &[u32]| {
        Some(
            ids.iter()
                .map(|&id| extrusion_body(id).id)
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(
        outputs,
        vec![
            bodies(&[1, 2, 4]),
            bodies(&[2, 1, 4]),
            bodies(&[3, 1, 2, 4]),
            bodies(&[4]),
        ]
    );
}

#[test]
fn edge_output_joins_reject_duplicate_topology_owners() {
    let body_id =
        BodyId::mint("test:model:entity#creo:test:body".to_string()).expect("identity grammar");
    let region_id =
        RegionId::mint("test:model:entity#creo:test:region".to_string()).expect("identity grammar");
    let shell_id =
        ShellId::mint("test:model:entity#creo:test:shell".to_string()).expect("identity grammar");
    let face_id =
        FaceId::mint("test:model:entity#creo:test:face".to_string()).expect("identity grammar");
    let loop_id =
        LoopId::mint("test:model:entity#creo:test:loop".to_string()).expect("identity grammar");
    let coedge_id =
        CoedgeId::mint("test:model:entity#creo:test:coedge".to_string()).expect("identity grammar");
    let edge_id =
        EdgeId::mint("test:model:entity#creo:test:edge".to_string()).expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: body_id.clone(),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.geometry.regions.push(Region::new(
        region_id.clone(),
        body_id.clone(),
        vec![shell_id.clone()],
    ));
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry.faces.push(Face {
        id: face_id.clone(),
        shell: shell_id.clone(),
        surface: SurfaceId::mint("test:model:entity#creo:test:surface".to_string())
            .expect("identity grammar"),
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![loop_id.clone()]),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.loops.push(IrLoop {
        id: loop_id.clone(),
        face: face_id.clone(),
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(vec![coedge_id.clone()], Vec::new())
                .expect("valid loop ring"),
        ),
    });
    ir.geometry.coedges.push(Coedge {
        id: coedge_id.clone(),
        owner_loop: loop_id.clone(),
        edge: edge_id.clone(),
        radial_next: coedge_id.clone(),
        sense: Sense::Forward,
        pcurves: Vec::new(),
        use_curve: None,
    });
    assert_eq!(
        TopologyOwners::new(&ir)
            .bodies_containing_edges(std::slice::from_ref(&edge_id))
            .expect("find the bodies containing the edges"),
        vec![body_id.clone()]
    );

    let mut duplicate_loop = ir.clone();
    duplicate_loop.geometry.loops.push(IrLoop {
        id: loop_id.clone(),
        face: FaceId::mint("test:model:entity#creo:ambiguous:face".to_string())
            .expect("identity grammar"),
        boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
            cadmpeg_ir::topology::LoopRing::new(vec![coedge_id.clone()], Vec::new())
                .expect("valid loop ring"),
        ),
    });
    assert!(TopologyOwners::new(&duplicate_loop)
        .bodies_containing_edges(std::slice::from_ref(&edge_id))
        .expect("find the bodies containing the edges")
        .is_empty());

    let mut duplicate_face = ir.clone();
    duplicate_face.geometry.faces.push(Face {
        id: face_id.clone(),
        shell: ShellId::mint("test:model:entity#creo:ambiguous:shell".to_string())
            .expect("identity grammar"),
        surface: SurfaceId::mint("test:model:entity#creo:test:surface-2".to_string())
            .expect("identity grammar"),
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    assert!(TopologyOwners::new(&duplicate_face)
        .bodies_containing_edges(std::slice::from_ref(&edge_id))
        .expect("find the bodies containing the edges")
        .is_empty());

    let mut duplicate_shell = ir.clone();
    duplicate_shell.geometry.shells.push(Shell::new(
        shell_id.clone(),
        RegionId::mint("test:model:entity#creo:ambiguous:region".to_string())
            .expect("identity grammar"),
    ));
    assert!(TopologyOwners::new(&duplicate_shell)
        .bodies_containing_edges(std::slice::from_ref(&edge_id))
        .expect("find the bodies containing the edges")
        .is_empty());

    let mut duplicate_region = ir.clone();
    duplicate_region.geometry.regions.push(Region::new(
        region_id.clone(),
        BodyId::mint("test:model:entity#creo:ambiguous:body".to_string())
            .expect("identity grammar"),
        Vec::new(),
    ));
    assert!(TopologyOwners::new(&duplicate_region)
        .bodies_containing_edges(std::slice::from_ref(&edge_id))
        .expect("find the bodies containing the edges")
        .is_empty());

    let mut duplicate_body = ir;
    duplicate_body.geometry.bodies.push(Body {
        id: body_id,
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    assert!(TopologyOwners::new(&duplicate_body)
        .bodies_containing_edges(std::slice::from_ref(&edge_id))
        .expect("find the bodies containing the edges")
        .is_empty());
}

#[test]
fn evaluated_sweep_body_joins_reject_duplicate_ids() {
    let mut ir = CadIr::empty();
    ir.geometry.bodies.push(Body {
        id: BodyId::mint("creo:feature:extrusion#40:body".to_string()).expect("identity grammar"),
        kind: BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    assert_eq!(
        evaluated_sweep_output_bodies(&ir, 40).expect("compute the evaluated sweep output bodies"),
        vec![BodyId::mint("creo:feature:extrusion#40:body".to_string()).expect("identity grammar")]
    );
    assert_eq!(
        evaluated_sweep_body_kind(&ir, "extrusion", 40),
        Some(BodyKind::Solid)
    );

    ir.geometry.bodies.push(Body {
        id: BodyId::mint("creo:feature:extrusion#40:body".to_string()).expect("identity grammar"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    assert!(evaluated_sweep_output_bodies(&ir, 40)
        .expect("compute the evaluated sweep output bodies")
        .is_empty());
    assert_eq!(evaluated_sweep_body_kind(&ir, "extrusion", 40), None);
}
