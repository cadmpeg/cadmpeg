// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalEdge, AsmHistoricalFaceSample,
    AsmHistoricalPoint, AsmHistoricalTopology,
};
use crate::records::feature::direction_frame::DesignDirectionFrame;
use crate::records::topology::construction::{
    DesignConstructionOperandGroupDraft, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandRole, DesignGroupSelection,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::test_support::history::history_scope;
use crate::test_support::operand_group_frame;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::math::{Point3, Vector3};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const GROUP: &str = "f3d:Design/BulkStream.dat:operand-group#90";

fn scope(kind: DesignFeatureKind, previous: Option<i64>) -> DesignParameterScope {
    history_scope(&format!("{STREAM}:scope#80"), kind, 80, None, previous)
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
        faces: vec![3].into(),
        edges: vec![7, 8].into(),
        vertices: vec![11, 12].into(),
        edge_vertices: vec![AsmHistoricalEdge {
            edge: 7,
            start_vertex: 11,
            end_vertex: 12,
        }]
        .into(),
        vertex_points: [(11, 21), (12, 22)]
            .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
            .to_vec()
            .into(),
        point_positions: [(21, 0.0), (22, 2.0)]
            .map(|(point, x)| AsmHistoricalPoint {
                point,
                position: Point3::new(x, 0.0, 0.0),
            })
            .to_vec()
            .into(),
        edge_samples: [(7, 1.0), (8, 5.0)]
            .map(|(edge, x)| {
                let direction = Some(Vector3::new(1.0, 0.0, 0.0));
                crate::test_support::history::edge_sample(edge, Point3::new(x, 0.0, 0.0), direction)
            })
            .to_vec()
            .into(),
        face_samples: vec![AsmHistoricalFaceSample {
            face: 3,
            surface: HistoricalFaceSurface::Plane(plane()),
            reversed: true,
        }]
        .into(),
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
        frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(921, 971))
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
        member_evidence: Vec::new(),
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
        plain_edge: false,
    };
    let face = DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot: 3,
        witness: Witness {
            surface: Some(InlineSurface::Plane(plane())),
            ..Witness::default()
        },
        reversed: true,
        plain_edge: false,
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

fn hole_scope(point: [f64; 3], control: u8, proven_slots: &[i64]) -> DesignParameterScope {
    use crate::records::feature::hole::{
        DesignHoleConstruction, DesignHoleExtent, DesignHoleFaceSelection, DesignHoleLocation,
    };
    use crate::records::identity::Located;
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
    use crate::records::topology::entity_selection::{
        DesignEntitySelectionFaceCandidate, SelectionSerializationForm,
    };
    use crate::records::topology::fillet::HistoricalBinding;

    let selection = DesignHoleFaceSelection {
        record_index: 100,
        byte_offset: 0,
        class_tag: "333".to_owned().try_into().unwrap(),
        asset_id: "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA"
            .to_owned()
            .try_into()
            .unwrap(),
        asset_id_offset: 0,
        context_id: "BBBBBBBB-BBBB-4BBB-8BBB-BBBBBBBBBBBB"
            .to_owned()
            .try_into()
            .unwrap(),
        context_id_offset: 0,
        serialization_form: SelectionSerializationForm::Zero,
        identity_record_index: 103,
        identity_record_offset: 0,
        primary_identity: 18044,
        primary_identity_offset: 0,
        secondary: None,
        historical_face_candidates: proven_slots
            .iter()
            .map(|slot| DesignEntitySelectionFaceCandidate {
                history_id: "f3d:one:history#0".to_owned(),
                historical: HistoricalBinding {
                    kind: AsmHistoricalEntityKind::Face,
                    entity_ref: *slot,
                    state_ids: vec![4],
                },
                face_slot: *slot,
            })
            .collect(),
        placement_face: None,
        next_record_index: 104,
        next_byte_offset: 0,
    };
    let construction = DesignHoleConstruction {
        point_record_index: 55,
        point_record_byte_offset: 0,
        position: crate::test_support::reals([0.0; 3]),
        position_offset: 0,
        direction: crate::test_support::reals([0.0, 0.0, 1.0]),
        direction_offset: 0,
        frame: DesignDirectionFrame::Owner,
        point_parameters: crate::test_support::reals([0.0; 2]),
        point_parameter_offsets: [0, 0],
        reference_type: 13,
        reference_type_offset: 0,
        tangent_point_data: None,
        input_records: vec![Located {
            value: 55,
            offset: 0,
        }],
        face_selection: Some(selection),
        plane_selection: None,
        locations: vec![DesignHoleLocation {
            record_index: 56,
            position: crate::test_support::reals(point),
            position_offset: 0,
            frame: DesignDirectionFrame::Owner,
            reference_type: 10,
            vertex_input: None,
            plane: None,
            edge: None,
        }],
    };
    let extent = DesignHoleExtent {
        leading_word: None,
        extent_control: Some(1),
        saved_non_distance_depth: None,
        direction_control: Some(Located {
            value: control,
            offset: 0,
        }),
        standard: None,
        hole_type: None,
    };
    let mut scope = scope(DesignFeatureKind::Hole, Some(4));
    if let crate::records::feature::scope::DesignScopePayloadMut::Hole(slot) = scope.payload_mut() {
        slot.point = Some(construction);
        slot.extent = Some(extent);
    }
    scope
}

fn hole_bound(scope: DesignParameterScope) -> DesignParameterScope {
    hole_bound_to(scope, topology())
}

/// Bind `scope`, a Hole whose transition ends in the state `result`.
fn hole_bound_to(
    scope: DesignParameterScope,
    result: AsmHistoricalTopology,
) -> DesignParameterScope {
    let mut scopes = [scope];
    let mut states = Vec::new();
    for (id, previous, record_ref, topology) in
        [(5, Some(4), 31, result), (4, None, 30, topology())]
    {
        let (mut state, _, _) = crate::test_support::history::linked_state(id, previous);
        state.parent = "f3d:one:history#0".to_owned();
        state.id = format!("{}:state#{id}", state.parent);
        states.push((
            state,
            Some(topology),
            vec![crate::history_records::AsmEntityVersion {
                entity_ref: 3,
                record_ref,
            }],
        ));
    }
    let mut histories = vec![crate::test_support::history::history(
        "f3d:one:history#0".to_owned(),
        0,
        None,
        false,
        states,
    )];
    let sources = Sources {
        groups: &[],
        faces: &[],
        edges: &[],
        identities: &[],
        entities: &[],
    };
    crate::test_support::with_decode_context(|ctx| {
        bind(&mut scopes, &sources, &mut histories, &HashMap::new(), ctx).unwrap();
    });
    let [scope] = scopes;
    scope
}

fn placement(scope: &DesignParameterScope) -> Option<i64> {
    scope
        .hole_construction()?
        .face_selection
        .as_ref()?
        .placement_face
        .map(|placed| placed.slot)
}

/// The plane face of the fixture is at 8 mm and faces down; points are in centimetres.
#[test]
fn a_hole_without_a_face_proof_starts_on_the_plane_face_that_holds_its_points() {
    let scope = hole_bound(hole_scope([0.1, 0.1, 0.8], 1, &[]));
    assert_eq!(placement(&scope), Some(3));
    assert_eq!(hole_start_face(&scope, &HashMap::new()), Some((3, true)));
    let slots = |scope: &DesignParameterScope| {
        scope
            .input_states
            .iter()
            .flat_map(|state| state.entities.iter().map(|entity| entity.slot))
            .collect::<Vec<_>>()
    };
    assert_eq!(slots(&scope), [3]);
}

/// The point and the direction of the Hole are stored in the frame of the root
/// component; the component of the Hole has a quarter turn about X.
#[test]
fn a_placement_face_holds_a_point_of_another_component() {
    let placed = |frame: &DesignDirectionFrame| {
        let mut scope = hole_scope([5.1, -0.8, 0.1], 1, &[]);
        let construction = scope.hole_construction_mut().unwrap();
        construction.direction = crate::test_support::reals([0.0, -1.0, 0.0]);
        construction.frame = frame.clone();
        construction.locations[0].frame = frame.clone();
        placement(&hole_bound(scope))
    };
    let root = crate::test_support::direction_frame::root_direction();
    assert_eq!(placed(&root), Some(3));
    assert_eq!(placed(&DesignDirectionFrame::Owner), None);
}

#[test]
fn a_placement_face_must_face_against_the_drilling_direction() {
    let scope = hole_bound(hole_scope([0.1, 0.1, 0.8], 0, &[]));
    assert_eq!(placement(&scope), None);
    assert_eq!(hole_start_face(&scope, &HashMap::new()), None);
    assert!(scope.input_states.is_empty());
}

#[test]
fn a_placement_face_must_hold_every_point() {
    let scope = hole_bound(hole_scope([0.1, 0.1, 0.9], 1, &[]));
    assert_eq!(placement(&scope), None);
}

#[test]
fn a_face_proof_replaces_the_placement_face() {
    let proven = hole_bound(hole_scope([0.1, 0.1, 0.9], 1, &[3]));
    assert_eq!(placement(&proven), None);
    assert_eq!(hole_start_face(&proven, &HashMap::new()), Some((3, false)));
    let conflicting = hole_bound(hole_scope([0.1, 0.1, 0.8], 1, &[3, 5]));
    assert_eq!(hole_start_face(&conflicting, &HashMap::new()), None);
}

/// The state after a hole of radius 0.5 mm at (`bore`, 1) mm into the face 3,
/// whose bore face 4 bounds the edge `rim`. Face 3 has the edge 60.
fn bored(bore: f64, rim: i64) -> AsmHistoricalTopology {
    use crate::history_records::{AsmHistoricalCoedge, AsmHistoricalRelation};
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    let cylinder = CylinderSurface::try_new(
        Point3::new(bore, 1.0, 2.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        0.5,
    )
    .unwrap();
    let mut result = topology();
    result.faces.push(4);
    result.loops = vec![40, 41].into();
    result.coedges = vec![50, 51].into();
    result.edges = vec![60, 61].into();
    result.face_samples = [
        (3, HistoricalFaceSurface::Plane(plane())),
        (4, HistoricalFaceSurface::Cylinder(cylinder)),
    ]
    .map(|(face, surface)| AsmHistoricalFaceSample {
        face,
        surface,
        reversed: true,
    })
    .to_vec()
    .into();
    let relation = |(owner_ref, member)| AsmHistoricalRelation {
        owner_ref,
        member_refs: vec![member],
    };
    result.face_loops = [(3, 40), (4, 41)].map(relation).to_vec().into();
    result.loop_coedges = [(40, 50), (41, 51)].map(relation).to_vec().into();
    result.coedge_topology = [(50, 40, 60), (51, 41, rim)]
        .map(|(coedge, owner_loop, edge)| AsmHistoricalCoedge {
            coedge,
            owner_loop,
            edge,
            next: coedge,
            previous: coedge,
            radial_next: coedge,
        })
        .to_vec()
        .into();
    result
}

#[test]
fn the_transition_of_a_hole_states_the_face_that_it_bores() {
    let start = |result| {
        let scope = hole_bound_to(hole_scope([0.1, 0.1, 0.8], 1, &[]), result);
        hole_start_face(&scope, &HashMap::new())
    };
    assert_eq!(start(bored(1.0, 60)), Some((3, false)));
    assert_eq!(start(bored(1.5, 60)), Some((3, true)), "another axis");
    assert_eq!(start(bored(1.0, 61)), Some((3, true)), "another rim");
}

/// The transition that drills a Hole updates the face that the Hole starts on.
#[test]
fn a_placement_face_must_be_updated_by_the_drilling_transition() {
    use crate::history_records::AsmHistoricalTransition;
    let drilled = |changed: bool| {
        let scope = hole_scope([0.1, 0.1, 0.8], 1, &[]);
        let state = |state_id, transition: Option<AsmHistoricalTransition>| AsmDeltaState {
            id: format!("f3d:one:history#0:state#{state_id}"),
            parent: "f3d:one:history#0".to_owned(),
            byte_offset: 0,
            state_id,
            version_flag: 1,
            state_flag: 0,
            previous_ref: None,
            next_ref: None,
            node_index: state_id,
            partner_ref: None,
            owner_ref: 0,
            bulletin_boards: Vec::new(),
            records: Vec::new(),
            transition,
        };
        let version = |record_ref| {
            vec![crate::history_records::AsmEntityVersion {
                entity_ref: 3,
                record_ref,
            }]
        };
        let history = crate::test_support::history::history(
            "f3d:one:history#0".to_owned(),
            0,
            None,
            false,
            vec![
                (
                    state(5, None),
                    Some(topology()),
                    version(30 + i64::from(changed)),
                ),
                (state(4, None), Some(topology()), version(30)),
            ],
        );
        let mut scopes = [scope];
        let sources = Sources {
            groups: &[],
            faces: &[],
            edges: &[],
            identities: &[],
            entities: &[],
        };
        let mut histories = vec![history];
        crate::test_support::with_decode_context(|ctx| {
            bind(&mut scopes, &sources, &mut histories, &HashMap::new(), ctx).unwrap();
        });
        let [scope] = scopes;
        placement(&scope)
    };
    assert_eq!(drilled(true), Some(3));
    assert_eq!(drilled(false), None);
}

/// The placement face of a Hole whose transition states no support face.
const PLACED: DesignPlacementFace = DesignPlacementFace {
    slot: 3,
    drilled: false,
};

fn direct_hole_history(changed: bool) -> AsmHistory {
    let mut states = Vec::new();
    for (id, previous, record_ref) in [(5, Some(4), 30 + i64::from(changed)), (4, None, 30)] {
        let (mut state, _, _) = crate::test_support::history::linked_state(id, previous);
        state.parent = "f3d:one:history#0".to_owned();
        state.id = format!("{}:state#{id}", state.parent);
        states.push((
            state,
            Some(topology()),
            vec![crate::history_records::AsmEntityVersion {
                entity_ref: 3,
                record_ref,
            }],
        ));
    }
    crate::test_support::history::history("f3d:one:history#0".to_owned(), 0, None, false, states)
}

#[test]
fn a_direct_hole_face_recipe_without_a_proof_uses_the_placement_plane() {
    let mut scope = hole_scope([0.1, 0.1, 0.8], 1, &[]);
    scope.hole_construction_mut().unwrap().face_selection = None;
    let mut operand = crate::test_support::history::bounded_face_operand(Vec::new());
    operand.group = None;
    operand.scope_record_index = scope.record_index;
    let mut operands = [operand];
    let mut histories = vec![direct_hole_history(true)];
    bind_direct_hole_start_faces(
        std::slice::from_ref(&scope),
        &mut operands,
        &histories,
        &HashMap::new(),
    );
    assert_eq!(
        direct_hole_start_face(&scope, &operands),
        Some((110, PLACED))
    );
    let mut scopes = [scope];
    let sources = Sources {
        groups: &[],
        faces: &operands,
        edges: &[],
        identities: &[],
        entities: &[],
    };
    crate::test_support::with_decode_context(|ctx| {
        bind(&mut scopes, &sources, &mut histories, &HashMap::new(), ctx).unwrap();
    });
    assert_eq!(scopes[0].input_states.len(), 1);
    assert_eq!(scopes[0].input_states[0].entities.len(), 1);
    assert_eq!(scopes[0].input_states[0].entities[0].slot, 3);
    crate::history::discard_projection_caches(&mut histories);
    assert_eq!(
        direct_hole_start_face(&scopes[0], &operands),
        Some((110, PLACED))
    );
}

#[test]
fn direct_hole_placement_keeps_face_proofs_and_rejects_the_other_drilling_side() {
    let scope = hole_scope([0.1, 0.1, 0.8], 1, &[]);
    let histories = vec![direct_hole_history(true)];
    let mut operand = crate::test_support::history::bounded_face_operand(Vec::new());
    operand.group = None;
    operand.scope_record_index = scope.record_index;
    operand.resolved_face_slots = vec![5];
    let mut operands = [operand];
    bind_direct_hole_start_faces(
        std::slice::from_ref(&scope),
        &mut operands,
        &histories,
        &HashMap::new(),
    );
    assert_eq!(direct_hole_start_face(&scope, &operands), None);
    operands[0].resolved_face_slots.clear();
    let opposite = hole_scope([0.1, 0.1, 0.8], 0, &[]);
    bind_direct_hole_start_faces(
        std::slice::from_ref(&opposite),
        &mut operands,
        &histories,
        &HashMap::new(),
    );
    assert_eq!(direct_hole_start_face(&opposite, &operands), None);
}

#[test]
fn a_hole_face_proof_must_name_the_preceding_state() {
    let scope = hole_scope([0.1, 0.1, 0.8], 1, &[3]);
    let selection = scope
        .hole_construction()
        .unwrap()
        .face_selection
        .as_ref()
        .unwrap();
    assert_eq!(
        selection.input_face_slot(Some("f3d:one:history#0"), Some(4)),
        Some((3, false))
    );
    assert_eq!(
        selection.input_face_slot(Some("f3d:one:history#0"), Some(5)),
        None
    );
    assert_eq!(
        selection.input_face_slot(Some("f3d:one:history#0"), Some(3)),
        None
    );
    assert_eq!(
        selection.input_face_slot(Some("f3d:one:history#0"), None),
        None
    );
}

#[test]
fn a_placement_face_requires_a_drilling_transition() {
    let scope = hole_scope([0.1, 0.1, 0.8], 1, &[]);
    let history = history("f3d:one:history#0", topology());
    assert!(history.topology(&history.states()[0]).is_some());
    assert_eq!(placement_face(&scope, &[history]), None);
}

#[test]
fn direct_hole_placement_requires_an_updated_face_and_a_drilling_transition() {
    let scope = hole_scope([0.1, 0.1, 0.8], 1, &[]);
    let mut operand = crate::test_support::history::bounded_face_operand(Vec::new());
    operand.group = None;
    operand.scope_record_index = scope.record_index;
    let mut operands = [operand];
    for history in [
        history("f3d:one:history#0", topology()),
        direct_hole_history(false),
    ] {
        bind_direct_hole_start_faces(
            std::slice::from_ref(&scope),
            &mut operands,
            &[history],
            &HashMap::new(),
        );
        assert_eq!(direct_hole_start_face(&scope, &operands), None);
    }
}

#[test]
fn a_face_proof_in_another_state_allows_a_unique_placement_face() {
    let mut scope = hole_scope([0.1, 0.1, 0.8], 1, &[9]);
    scope
        .hole_construction_mut()
        .unwrap()
        .face_selection
        .as_mut()
        .unwrap()
        .historical_face_candidates[0]
        .historical
        .state_ids = vec![2, 3];
    let scope = hole_bound(scope);
    assert_eq!(placement(&scope), Some(3));
    assert_eq!(hole_start_face(&scope, &HashMap::new()), Some((3, true)));
}

/// The start face of a direct face recipe of a Hole whose transition deletes
/// the plane face 3 on the surface slot 40 and inserts the face 6 with `surface`
/// on the slot `carrier`. It also updates the coplanar face 9 where `updated`.
/// The state before the Hole lies in another history where `apart`.
fn start_of_a_replaced_face(
    surface: HistoricalFaceSurface,
    carrier: i64,
    updated: bool,
    apart: bool,
) -> Option<(u32, DesignPlacementFace)> {
    let bindings = |rows: &[(i64, i64)]| {
        rows.iter()
            .map(|&(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
            .collect::<Vec<_>>()
            .into()
    };
    let version = |entity_ref, record_ref| crate::history_records::AsmEntityVersion {
        entity_ref,
        record_ref,
    };
    let mut before = topology();
    before.faces = vec![3, 9].into();
    before.face_surfaces = bindings(&[(3, 40), (9, 41)]);
    before.face_samples = [3, 9]
        .map(|face| AsmHistoricalFaceSample {
            face,
            surface: HistoricalFaceSurface::Plane(plane()),
            reversed: true,
        })
        .to_vec()
        .into();
    let mut after = topology();
    after.faces = vec![6, 9].into();
    after.face_surfaces = bindings(&[(6, carrier), (9, 41)]);
    after.face_samples = vec![AsmHistoricalFaceSample {
        face: 6,
        surface,
        reversed: true,
    }]
    .into();
    let state = |id, previous, topology, versions| {
        let (mut state, _, _) = crate::test_support::history::linked_state(id, previous);
        state.parent = "f3d:one:history#0".to_owned();
        state.id = format!("{}:state#{id}", state.parent);
        (state, Some(topology), versions)
    };
    let linked = |id: &str, states| {
        crate::test_support::history::history(id.to_owned(), 0, None, false, states)
    };
    let versions_after = vec![version(6, 60), version(9, 90 + i64::from(updated))];
    let versions_before = vec![version(3, 30), version(9, 90)];
    let older = if apart { 3 } else { 4 };
    let mut histories = vec![linked(
        "f3d:one:history#0",
        vec![
            state(5, Some(older), after, versions_after),
            state(older, None, before.clone(), versions_before.clone()),
        ],
    )];
    if apart {
        histories.push(linked(
            "f3d:two:history#0",
            vec![state(4, None, before, versions_before)],
        ));
    }
    let mut scope = hole_scope([0.1, 0.1, 0.8], 1, &[]);
    scope.hole_construction_mut().unwrap().face_selection = None;
    let mut operand = crate::test_support::history::bounded_face_operand(Vec::new());
    operand.group = None;
    operand.scope_record_index = scope.record_index;
    let mut operands = [operand];
    bind_direct_hole_start_faces(
        std::slice::from_ref(&scope),
        &mut operands,
        &histories,
        &HashMap::new(),
    );
    direct_hole_start_face(&scope, &operands)
}

#[test]
fn a_hole_starts_on_the_plane_face_that_its_transition_replaces() {
    let top = || HistoricalFaceSurface::Plane(plane());
    let start = |carrier, updated| start_of_a_replaced_face(top(), carrier, updated, false);
    assert_eq!(start(40, false), Some((110, PLACED)));
    // The inserted face lies on another surface slot.
    assert_eq!(start(42, false), None);
    // An updated face keeps precedence.
    let updated = DesignPlacementFace { slot: 9, ..PLACED };
    assert_eq!(start(40, true), Some((110, updated)));
}

#[test]
fn a_surface_slot_that_takes_another_surface_replaces_no_start_face() {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let bore = CylinderSurface::try_new(Point3::new(1.0, 1.0, 8.0), axis, reference, 0.5).unwrap();
    let bore = HistoricalFaceSurface::Cylinder(bore);
    assert_eq!(start_of_a_replaced_face(bore, 40, false, false), None);
    let lower = PlaneSurface::try_new(Point3::new(0.0, 0.0, 6.0), axis, reference).unwrap();
    let lower = HistoricalFaceSurface::Plane(lower);
    assert_eq!(start_of_a_replaced_face(lower, 40, false, false), None);
}

#[test]
fn a_replaced_start_face_lies_in_the_history_of_the_drilling_transition() {
    let top = HistoricalFaceSurface::Plane(plane());
    assert_eq!(start_of_a_replaced_face(top, 40, false, true), None);
}
