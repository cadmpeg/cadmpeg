// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalEdge, AsmHistoricalFaceSample,
    AsmHistoricalPoint,
};
use crate::records::topology::construction::{
    DesignConstructionOperandGroupDraft, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandGroupFrameDraft, DesignConstructionOperandRole, DesignGroupSelection,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const GROUP: &str = "f3d:Design/BulkStream.dat:operand-group#90";

fn scope(kind: DesignFeatureKind, previous: Option<i64>) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(&format!("{STREAM}:scope#80"), kind, 80);
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = previous;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn history(id: &str, topology: AsmHistoricalTopology) -> AsmHistory {
    let state = AsmDeltaState {
        id: format!("{id}:state#4"),
        parent: id.to_owned(),
        byte_offset: 0,
        state_id: 4,
        version_flag: 1,
        state_flag: 0,
        previous_ref: None,
        next_ref: None,
        node_index: 0,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: Vec::new(),
        records: Vec::new(),
        transition: None,
    };
    crate::test_support::history::history(
        id.to_owned(),
        0,
        None,
        false,
        vec![(state, Some(topology), Vec::new())],
    )
}

fn plane() -> PlaneSurface {
    PlaneSurface::try_new(
        Point3::new(0.0, 0.0, 8.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap()
}

/// A state with the edges 7 and 8, of which 7 has ends, and the plane face 3.
fn topology() -> AsmHistoricalTopology {
    AsmHistoricalTopology {
        faces: vec![3],
        edges: vec![7, 8],
        vertices: vec![11, 12],
        edge_vertices: vec![AsmHistoricalEdge {
            edge: 7,
            start_vertex: 11,
            end_vertex: 12,
        }],
        vertex_points: [(11, 21), (12, 22)]
            .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
            .to_vec(),
        point_positions: [(21, 0.0), (22, 2.0)]
            .map(|(point, x)| AsmHistoricalPoint {
                point,
                position: Point3::new(x, 0.0, 0.0),
            })
            .to_vec(),
        edge_samples: [(7, 1.0), (8, 5.0)]
            .map(|(edge, x)| {
                let direction = Some(Vector3::new(1.0, 0.0, 0.0));
                crate::test_support::history::edge_sample(edge, Point3::new(x, 0.0, 0.0), direction)
            })
            .to_vec(),
        face_samples: vec![AsmHistoricalFaceSample {
            face: 3,
            surface: HistoricalFaceSurface::Plane(plane()),
            reversed: true,
        }],
        ..AsmHistoricalTopology::default()
    }
}

fn group(
    entity: DesignGroupEntity,
    member_slots: Vec<Option<i64>>,
    slots: Vec<i64>,
) -> DesignConstructionOperandGroup {
    let mut group = DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: GROUP.into(),
        scope_record_index: 80,
        scope_reference_ordinal: 4,
        record_index: 90,
        byte_offset: 900,
        class_tag: "317".to_owned().try_into().unwrap(),
        members: vec![crate::records::identity::Located {
            value: 201,
            offset: 926,
        }],
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 921,
                opaque_index: 1,
                opaque_index_offset: 971,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 975,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5),
        role_offset: 953,
        paired_class_tag: "318".to_owned().try_into().unwrap(),
        paired_byte_offset: 1000,
    })
    .unwrap();
    group.selected = Some(DesignGroupSelection {
        entity,
        state_id: 4,
        member_slots,
        slots,
        inferred: false,
    });
    group
}

fn bound(
    scope: DesignParameterScope,
    groups: &[DesignConstructionOperandGroup],
    mut histories: Vec<AsmHistory>,
    scope_histories: &HashMap<String, String>,
) -> Vec<DesignInputState> {
    let mut scopes = [scope];
    let sources = Sources {
        groups,
        faces: &[],
        edges: &[],
        identities: &[],
        entities: &[],
    };
    crate::test_support::with_decode_context(|ctx| {
        bind(&mut scopes, &sources, &mut histories, scope_histories, ctx).unwrap();
    });
    let [scope] = scopes;
    scope.input_states
}

#[test]
fn a_state_holds_the_geometry_of_the_entities_that_the_operands_select() {
    let point = |x| FinitePoint3::new(Point3::new(x, 0.0, 0.0)).unwrap();
    let edges = group(DesignGroupEntity::Edge, vec![Some(7), None], vec![7, 8, 99]);
    let faces = group(DesignGroupEntity::Face, vec![Some(3)], Vec::new());
    let states = bound(
        scope(DesignFeatureKind::Fillet, Some(4)),
        &[edges, faces],
        vec![history("f3d:one:history#0", topology())],
        &HashMap::new(),
    );
    let along = UnitVector3::new(Vector3::new(1.0, 0.0, 0.0));
    let edge = |slot, x, endpoints| DesignInputEntity {
        entity: DesignGroupEntity::Edge,
        slot,
        witness: Witness {
            point: Some(point(x)),
            direction: along,
            endpoints,
            ..Witness::default()
        },
        reversed: false,
    };
    let face = DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot: 3,
        witness: Witness {
            surface: Some(InlineSurface::Plane(plane())),
            ..Witness::default()
        },
        reversed: true,
    };
    assert_eq!(
        states,
        [DesignInputState {
            state_id: 4,
            empty: false,
            entities: vec![
                edge(7, 1.0, Some([point(0.0), point(2.0)])),
                edge(8, 5.0, None),
                face
            ],
        }]
    );
}

/// The feature that makes the first solid reads an empty state.
#[test]
fn only_a_feature_that_makes_a_solid_reads_the_empty_state() {
    let bind = |kind, topology| {
        bound(
            scope(kind, Some(4)),
            &[],
            vec![history("f3d:one:history#0", topology)],
            &HashMap::new(),
        )
    };
    let empty = [DesignInputState {
        state_id: 4,
        empty: true,
        entities: Vec::new(),
    }];
    assert_eq!(
        bind(DesignFeatureKind::Extrude, AsmHistoricalTopology::default()),
        empty
    );
    assert_eq!(bind(DesignFeatureKind::Extrude, topology()), []);
    assert_eq!(
        bind(DesignFeatureKind::Fillet, AsmHistoricalTopology::default()),
        []
    );
}

/// Two histories can hold one state number. The bound history of the scope
/// holds its states.
#[test]
fn the_bound_history_of_the_scope_holds_its_states() {
    let histories = || {
        vec![
            history("f3d:one:history#0", AsmHistoricalTopology::default()),
            history("f3d:two:history#0", topology()),
        ]
    };
    let scope = || scope(DesignFeatureKind::Extrude, Some(4));
    let of = |history: &str| HashMap::from([(scope().id, history.to_owned())]);
    let one = of("f3d:one:history#0");
    assert!(bound(scope(), &[], histories(), &one)[0].empty);
    assert_eq!(
        bound(scope(), &[], histories(), &of("f3d:two:history#0")),
        []
    );
    assert_eq!(bound(scope(), &[], histories(), &HashMap::new()), []);
}
