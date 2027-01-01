// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::scope_histories::ScopeHistories;
use crate::test_support::history::history_scope;
use crate::test_support::operand_group_frame;
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
    AsmHistoricalFaceSample, AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::direction_frame::DesignDirectionFrame;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroupDraft, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandRole, DesignGroupSelection,
};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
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
        scope_reference_ordinal: 4,
        byte_offset: 900,
        class_tag: "317".to_owned().try_into().unwrap(),
        frame: DesignConstructionOperandGroupFrame::try_from(operand_group_frame(921, 971))
            .unwrap(),
        role_offset: 953,
        paired_class_tag: "318".to_owned().try_into().unwrap(),
        paired_byte_offset: 1000,
        ..crate::design::test_support::operand_group_draft(
            GROUP.into(),
            80,
            90,
            vec![cadmpeg_f3d_native::records::identity::Located {
                value: 201,
                offset: 926,
            }],
            DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5),
        )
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
    scope_histories: &ScopeHistories,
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
        &ScopeHistories::default(),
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
#[test]
fn the_bound_history_of_the_scope_holds_its_states() {
    let histories = || {
        vec![
            history("f3d:one:history#0", AsmHistoricalTopology::default()),
            history("f3d:two:history#0", topology()),
        ]
    };
    let scope = || scope(DesignFeatureKind::Extrude, Some(4));
    let of = |history: &str| {
        crate::test_support::history::settled_histories([(scope().id, history.to_owned())])
    };
    let one = of("f3d:one:history#0");
    assert!(bound(scope(), &[], histories(), &one)[0].empty);
    assert_eq!(
        bound(scope(), &[], histories(), &of("f3d:two:history#0")),
        []
    );
    assert_eq!(
        bound(scope(), &[], histories(), &ScopeHistories::default()),
        []
    );
}

fn hole_scope(point: [f64; 3], control: u8, proven_slots: &[i64]) -> DesignParameterScope {
    use cadmpeg_f3d_native::records::feature::hole::{
        DesignHoleConstruction, DesignHoleExtent, DesignHoleFaceSelection, DesignHoleLocation,
    };
    use cadmpeg_f3d_native::records::identity::Located;
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
    use cadmpeg_f3d_native::records::topology::entity_selection::{
        DesignEntitySelectionFaceCandidate, SelectionSerializationForm,
    };
    use cadmpeg_f3d_native::records::topology::fillet::HistoricalBinding;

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
            vertex_record: None,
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
    if let cadmpeg_f3d_native::records::feature::scope::DesignScopePayloadMut::Hole(slot) =
        scope.payload_mut()
    {
        slot.point = Some(construction);
        slot.extent = Some(extent);
    }
    scope
}
fn hole_bound(scope: DesignParameterScope) -> DesignParameterScope {
    hole_bound_to(scope, topology())
}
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
            vec![cadmpeg_f3d_native::history_records::AsmEntityVersion {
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
        bind(
            &mut scopes,
            &sources,
            &mut histories,
            &ScopeHistories::default(),
            ctx,
        )
        .unwrap();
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
#[test]
fn a_hole_without_a_face_proof_starts_on_the_plane_face_that_holds_its_points() {
    let scope = hole_bound(hole_scope([0.1, 0.1, 0.8], 1, &[]));
    assert_eq!(placement(&scope), Some(3));
    assert_eq!(
        hole_start_face(&scope, &ScopeHistories::default()),
        Some((3, StartFaceEvidence::Placement))
    );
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

/// f3d.md: the face is normal to the drilling axis, the inserted cylinder is
/// about that axis through the entry point, and the two faces share an edge. The
/// component of the Hole has a quarter turn about X.
#[test]
fn a_transition_proves_the_start_face_of_a_hole_at_a_point_of_another_component() {
    let relation = |owner_ref, member| AsmHistoricalRelation {
        owner_ref,
        member_refs: vec![member],
    };
    let bore = CylinderSurface::try_new(
        Point3::new(1.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        0.5,
    )
    .unwrap();
    let mut result = topology();
    result.faces = vec![3, 6].into();
    result.face_samples.push(AsmHistoricalFaceSample {
        face: 6,
        surface: HistoricalFaceSurface::Cylinder(bore),
        reversed: true,
    });
    result.face_loops = vec![relation(3, 13), relation(6, 16)].into();
    result.loop_coedges = vec![relation(13, 23), relation(16, 26)].into();
    result.coedge_topology = [(23, 13), (26, 16)]
        .map(|(coedge, owner_loop)| AsmHistoricalCoedge {
            coedge,
            owner_loop,
            edge: 7,
            next: coedge,
            previous: coedge,
            radial_next: coedge,
        })
        .to_vec()
        .into();
    let mut scope = hole_scope([5.1, -0.8, 0.1], 1, &[]);
    let construction = scope.hole_construction_mut().unwrap();
    construction.direction = crate::test_support::reals([0.0, -1.0, 0.0]);
    construction.frame = crate::test_support::direction_frame::root_direction();
    construction.locations[0].frame = construction.frame.clone();
    assert_eq!(
        hole_start_face(&hole_bound_to(scope, result), &ScopeHistories::default()),
        Some((3, StartFaceEvidence::Stated))
    );
}
const PLACED: DesignPlacementFace = DesignPlacementFace {
    slot: 3,
    drilled: false,
    replaced: true,
};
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
    let version = |entity_ref, record_ref| cadmpeg_f3d_native::history_records::AsmEntityVersion {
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
        &ScopeHistories::default(),
    );
    direct_hole_start_face(&scope, &operands)
}
#[test]
fn a_hole_starts_on_the_plane_face_that_its_transition_replaces() {
    let top = || HistoricalFaceSurface::Plane(plane());
    let start = |carrier, updated| start_of_a_replaced_face(top(), carrier, updated, false);
    assert_eq!(start(40, false), Some((110, PLACED)));
    assert_eq!(start(42, false), None);
    let updated = DesignPlacementFace {
        slot: 9,
        replaced: false,
        ..PLACED
    };
    assert_eq!(start(40, true), Some((110, updated)));
}

#[test]
fn replaced_hole_start_face_rejects_duplicate_face_surface_bindings() {
    use cadmpeg_f3d_native::history_records::{AsmHistoricalTransition, AsmStateSnapshot};
    let bindings = |rows: &[(i64, i64)]| {
        rows.iter()
            .map(|&(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
            .collect::<Vec<_>>()
            .into()
    };
    let mut before = topology();
    before.faces = vec![3, 9].into();
    before.face_surfaces = bindings(&[(3, 40), (3, 42), (9, 41)]);
    let mut after = topology();
    after.faces = vec![6, 9].into();
    after.face_surfaces = bindings(&[(6, 40), (9, 41)]);
    let versions_before = std::collections::BTreeMap::from([(3, 30), (9, 90)]);
    let versions_after = std::collections::BTreeMap::from([(6, 60), (9, 90)]);
    let older = AsmStateSnapshot {
        state_id: 4,
        topology: &before,
        versions: &versions_before,
    };
    let newer = AsmStateSnapshot {
        state_id: 5,
        topology: &after,
        versions: &versions_after,
    };
    assert!(AsmHistoricalTransition::between(Some(older), newer).is_none());
    assert_eq!(
        crate::history::topology_rows::surface_of_face(&before, 3),
        None
    );
}
