// SPDX-License-Identifier: Apache-2.0

use super::{bind, DatumInputName, DatumInputPick, DatumLocus, DatumRecipe};
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalEdgeSample, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPersistentSubentityTag, AsmHistoricalPlane, AsmHistoricalPoint,
    AsmHistoricalRelation, AsmHistoricalSurfaceAxis, AsmHistoricalTopology,
};
use crate::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::test_support::history::{
    delta_state, history, three_faces_at_one_vertex, two_scope_timeline, unlocated_recipe_reference,
};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashMap;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const RECORD: u32 = 200;
const CORNER: Point3 = Point3 {
    x: 40.0,
    y: 30.0,
    z: 0.0,
};
const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const Y: Vector3 = Vector3 {
    x: 0.0,
    y: 1.0,
    z: 0.0,
};
const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

fn tag(token: &str, face: i64) -> AsmHistoricalPersistentSubentityTag {
    AsmHistoricalPersistentSubentityTag {
        entity_kind: AsmHistoricalEntityKind::Face,
        entity_ref: face,
        selector: 1,
        token: token.to_owned(),
        token_integer: 0,
        design_references: vec![301],
        discriminator: 0,
        ordinal: 0,
    }
}

/// The faces 10, 11 and 12 at vertex 40, with the names 6, 2 and 5. The faces
/// 10 and 12 share the straight edge 2000 along x from vertex 40 to vertex 41.
/// The faces 10 and 11 lie in z = 0, and 12 is a cylinder about the line of
/// the edge. The edge 2001 is a circle about (0, 0, 7), and the edge 2002 is
/// straight along y from vertex 42 to vertex 40.
fn state() -> AsmHistoricalTopology {
    let mut topology = three_faces_at_one_vertex();
    let mut coedges = topology.coedge_topology.to_vec();
    for coedge in &mut coedges {
        if coedge.coedge == 1006 {
            coedge.edge = 2000;
        }
    }
    let surface = |entity| AsmHistoricalCarrierBinding {
        entity,
        carrier: entity + 100,
    };
    let plane = |surface| AsmHistoricalPlane {
        surface,
        origin: Point3::new(0.0, 0.0, 0.0),
        normal: Z,
    };
    topology.coedge_topology = coedges.into();
    topology.persistent_subentity_tags = vec![tag("6", 10), tag("2", 11), tag("5", 12)].into();
    topology.face_surfaces = vec![surface(10), surface(11), surface(12)].into();
    topology.surface_planes = vec![plane(110), plane(111)].into();
    topology.surface_axes = vec![AsmHistoricalSurfaceAxis {
        surface: 112,
        origin: CORNER,
        direction: X,
    }]
    .into();
    topology.vertex_points = [(40, 50), (41, 51), (42, 52)]
        .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
        .to_vec()
        .into();
    topology.point_positions = [
        (50, CORNER),
        (51, Point3::new(60.0, 30.0, 0.0)),
        (52, Point3::new(40.0, 10.0, 0.0)),
    ]
    .map(|(point, position)| AsmHistoricalPoint { point, position })
    .to_vec()
    .into();
    topology.edge_samples = [
        (2000, Point3::new(50.0, 30.0, 0.0)),
        (2002, Point3::new(40.0, 20.0, 0.0)),
    ]
    .map(|(edge, interior)| AsmHistoricalEdgeSample {
        edge,
        interior,
        tangent: None,
        bounds: None,
        carrier: None,
    })
    .to_vec()
    .into();
    topology.edge_curves = vec![AsmHistoricalOptionalCarrierBinding {
        entity: 2001,
        carrier: Some(3001),
    }]
    .into();
    topology.curve_axes = vec![AsmHistoricalCurveAxis {
        curve: 3001,
        origin: Point3::new(0.0, 0.0, 7.0),
        direction: Z,
    }]
    .into();
    topology
}

/// The inputs of a datum of `kind` after a feature that leaves `topology`,
/// whose input names the faces with `tokens`.
fn read(
    kind: DesignFeatureKind,
    topology: AsmHistoricalTopology,
    recipe: ConstructionRecipeKind,
    tokens: &[&str],
    locus: DatumLocus,
) -> Vec<DesignDatumInput> {
    let states = vec![(4, topology)];
    read_among(
        kind,
        &[("f3d:history", states)],
        &HashMap::new(),
        recipe,
        tokens,
        locus,
    )
}

/// The inputs of a datum of `kind` after a feature that leaves the state 4 of
/// one of `histories`, each with the numbers of its states.
fn read_among(
    kind: DesignFeatureKind,
    histories: &[(&str, Vec<(i64, AsmHistoricalTopology)>)],
    scope_histories: &HashMap<String, String>,
    recipe: ConstructionRecipeKind,
    tokens: &[&str],
    locus: DatumLocus,
) -> Vec<DesignDatumInput> {
    let mut feature = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#1"),
        DesignFeatureKind::Extrude,
        1,
    );
    feature
        .try_edit(|draft| draft.history_state_id = Some(4))
        .unwrap();
    let datum = DesignParameterScope::empty(&format!("{STREAM}:design-parameter-scope#2"), kind, 2);
    let mut scopes = vec![feature, datum];
    let histories = histories
        .iter()
        .map(|(id, states)| {
            let states = (0..).zip(states).map(|(node_index, (number, topology))| {
                (
                    AsmDeltaState {
                        node_index,
                        ..delta_state(format!("{id}:state#{node_index}"), id, *number)
                    },
                    Some(topology.clone()),
                    Vec::new(),
                )
            });
            history((*id).to_owned(), 0, None, false, states.collect())
        })
        .collect::<Vec<_>>();
    bind(
        &mut scopes,
        vec![DatumInputPick {
            scope: 1,
            record_index: RECORD,
            name: DatumInputName::Recipe(DatumRecipe {
                kind: recipe,
                references: tokens
                    .iter()
                    .map(|token| unlocated_recipe_reference(1, token, 301, &[]))
                    .collect(),
                locus,
            }),
        }],
        &[two_scope_timeline(STREAM, [1, 2])],
        &histories,
        scope_histories,
    )
    .unwrap();
    assert!(scopes[0].datum_inputs.is_empty());
    scopes.remove(1).datum_inputs
}

fn axis(
    recipe: ConstructionRecipeKind,
    tokens: &[&str],
    locus: DatumLocus,
) -> Vec<DesignDatumInput> {
    read(DesignFeatureKind::WorkAxis, state(), recipe, tokens, locus)
}

fn entity(kind: DesignDatumEntityKind, slot: i64, ranked: bool) -> Vec<DesignDatumInput> {
    vec![DesignDatumInput {
        record_index: RECORD,
        entity: Some(DesignDatumEntity {
            state_id: 4,
            kind,
            slot,
            brep_source: None,
            ranked,
        }),
        point_native_id: None,
    }]
}

#[test]
fn a_vertex_recipe_selects_the_named_vertex_at_the_stored_point() {
    let names = ["6", "2", "5"];
    assert_eq!(
        axis(
            ConstructionRecipeKind::Vertex,
            &names,
            DatumLocus::Point(CORNER)
        ),
        entity(DesignDatumEntityKind::Vertex, 40, false)
    );
    let beside = DatumLocus::Point(Point3::new(40.0, 30.0, 1.0));
    assert!(axis(ConstructionRecipeKind::Vertex, &names, beside).is_empty());
}

#[test]
fn an_edge_recipe_selects_the_edge_between_named_faces_on_the_stored_line() {
    let names = ["6", "5"];
    let line = |direction| DatumLocus::Line(Point3::new(0.0, 30.0, 0.0), direction);
    assert_eq!(
        axis(ConstructionRecipeKind::Edge, &names, line(X)),
        entity(DesignDatumEntityKind::Edge, 2000, false)
    );
    assert!(axis(ConstructionRecipeKind::Edge, &names, line(Y)).is_empty());
    assert!(
        axis(ConstructionRecipeKind::Edge, &["6"], line(X)).is_empty(),
        "the face across the edge carries no name of the recipe"
    );
}

#[test]
fn a_circular_edge_agrees_with_its_centre() {
    let center = |z| DatumLocus::Point(Point3::new(0.0, 0.0, z));
    assert_eq!(
        axis(ConstructionRecipeKind::Edge, &["6"], center(7.0)),
        entity(DesignDatumEntityKind::Edge, 2001, false)
    );
    assert!(axis(ConstructionRecipeKind::Edge, &["6"], center(6.0)).is_empty());
}

#[test]
fn a_sole_edge_at_a_point_is_ranked_beside_a_curve_that_is_not_checked() {
    assert_eq!(
        axis(
            ConstructionRecipeKind::Edge,
            &["6"],
            DatumLocus::Point(CORNER)
        ),
        entity(DesignDatumEntityKind::Edge, 2002, true),
        "the circular edge 2001 can hold the point"
    );
}

#[test]
fn a_face_recipe_selects_the_face_that_its_first_operand_names() {
    use ConstructionRecipeKind::{BoundedFace, Face};
    let plane = entity(DesignDatumEntityKind::Face, 11, false);
    for (recipe, names, locus, expected) in [
        (
            BoundedFace,
            ["2", "5"],
            DatumLocus::Normal(CORNER, Z),
            plane.clone(),
        ),
        (Face, ["2", "5"], DatumLocus::Point(CORNER), plane.clone()),
        (Face, ["2", "5"], DatumLocus::Line(CORNER, X), plane.clone()),
        (Face, ["2", "5"], DatumLocus::Axis(CORNER, Z), plane),
        (
            Face,
            ["5", "2"],
            DatumLocus::Line(CORNER, X),
            entity(DesignDatumEntityKind::Face, 12, false),
        ),
        (Face, ["2", "5"], DatumLocus::Normal(CORNER, X), Vec::new()),
        (Face, ["5", "2"], DatumLocus::Normal(CORNER, Z), Vec::new()),
    ] {
        assert_eq!(axis(recipe, &names, locus), expected, "{names:?} {locus:?}");
    }
}

#[test]
fn of_faces_with_one_name_the_one_among_more_named_faces_is_selected() {
    let mut topology = state();
    topology.persistent_subentity_tags = vec![tag("6", 10), tag("6", 11), tag("5", 12)].into();
    let locus = DatumLocus::Normal(CORNER, Z);
    let faces = |topology, names: &[&str]| {
        read(
            DesignFeatureKind::WorkAxis,
            topology,
            ConstructionRecipeKind::BoundedFace,
            names,
            locus,
        )
    };
    assert_eq!(
        faces(topology.clone(), &["6", "5"]),
        entity(DesignDatumEntityKind::Face, 10, true)
    );
    assert!(
        faces(topology, &["6"]).is_empty(),
        "no name tells the two faces apart"
    );
}

/// The faces 10, 11 and 12 are pieces of one plane face with the name 6. The
/// pieces 10 and 12 share an edge, and the piece 11 shares one with the face
/// 13, which has the name 5.
#[test]
fn the_own_name_of_a_split_face_does_not_count_for_a_piece_beside_another() {
    let mut topology = state();
    let plane = |surface| AsmHistoricalPlane {
        surface,
        origin: Point3::new(0.0, 0.0, 0.0),
        normal: Z,
    };
    let relation = |owner_ref, member| AsmHistoricalRelation {
        owner_ref,
        member_refs: vec![member],
    };
    topology.faces.push(13);
    topology.loops.push(113);
    topology.coedges.push(1009);
    let mut face_loops = topology.face_loops.to_vec();
    face_loops.push(relation(13, 113));
    topology.face_loops = face_loops.into();
    let mut loop_coedges = topology.loop_coedges.to_vec();
    loop_coedges.push(relation(113, 1009));
    topology.loop_coedges = loop_coedges.into();
    let mut coedges = topology.coedge_topology.to_vec();
    coedges.push(AsmHistoricalCoedge {
        coedge: 1009,
        owner_loop: 113,
        edge: 2003,
        next: 1009,
        previous: 1009,
        radial_next: 1009,
    });
    topology.coedge_topology = coedges.into();
    topology.surface_planes = vec![plane(110), plane(111), plane(112)].into();
    topology.surface_axes = Vec::new().into();
    topology.persistent_subentity_tags =
        vec![tag("6", 10), tag("6", 11), tag("6", 12), tag("5", 13)].into();
    let select = |names: &[&str]| {
        read(
            DesignFeatureKind::WorkAxis,
            topology.clone(),
            ConstructionRecipeKind::Face,
            names,
            DatumLocus::Normal(CORNER, Z),
        )
    };
    assert_eq!(
        select(&["6", "5"]),
        entity(DesignDatumEntityKind::Face, 11, true)
    );
    assert!(select(&["6"]).is_empty());
}

/// A state number that another history repeats, or that two histories hold,
/// does not hide the state of the feature before the datum.
#[test]
fn a_datum_selects_in_the_history_of_the_feature_before_it() {
    let bound = HashMap::from([(
        format!("{STREAM}:design-parameter-scope#1"),
        "f3d:own".to_owned(),
    )]);
    let own = ("f3d:own", vec![(4, state())]);
    let repeated = ("f3d:other", vec![(4, state()), (4, state())]);
    let single = ("f3d:other", vec![(4, state())]);
    for (other, scope_histories, selected) in [
        (&repeated, HashMap::new(), true),
        (&single, bound, true),
        (&single, HashMap::new(), false),
    ] {
        let inputs = read_among(
            DesignFeatureKind::CoordinateSystem,
            &[own.clone(), other.clone()],
            &scope_histories,
            ConstructionRecipeKind::Vertex,
            &["6", "2", "5"],
            DatumLocus::Point(CORNER),
        );
        let [input] = inputs.as_slice() else {
            panic!("one input");
        };
        assert_eq!(input.entity.is_some(), selected);
    }
}

#[test]
fn a_coordinate_frame_states_an_input_that_selects_nothing() {
    let inputs = read(
        DesignFeatureKind::CoordinateSystem,
        state(),
        ConstructionRecipeKind::Vertex,
        &["9"],
        DatumLocus::Point(CORNER),
    );
    assert_eq!(
        inputs,
        [DesignDatumInput {
            record_index: RECORD,
            entity: None,
            point_native_id: None,
        }]
    );
}
