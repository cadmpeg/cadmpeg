// SPDX-License-Identifier: Apache-2.0

use super::{bind, DatumBody, DatumInputName, DatumInputPick, DatumLocus, DatumRecipe};
use crate::design::scope_histories::HistoryDraft;
use crate::test_support::history::{
    authored_timeline, delta_state, history, three_faces_at_one_vertex, unlocated_recipe_reference,
};
use cadmpeg_f3d_native::history_records::{
    AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
    AsmHistoricalEdgeSample, AsmHistoricalFaceSample, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalPersistentSubentityTag, AsmHistoricalPlane, AsmHistoricalPoint,
    AsmHistoricalRelation, AsmHistoricalSurfaceAxis, AsmHistoricalTopology, HistoricalFaceSurface,
};
use cadmpeg_f3d_native::records::feature::datum_input::{
    DesignDatumEntity, DesignDatumEntityKind, DesignDatumInput,
};
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudeStart};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignExtrudeScope, DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface, SphereSurface, TorusSurface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const HISTORY: &str = "f3d:Breps.BlobParts/model.smbh:asm-history#1";
const MODEL_BLOB: &str = "model.smbh";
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
    crate::test_support::history::face_name_tag(face, token, &[301])
}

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
    .map(|(edge, interior)| AsmHistoricalEdgeSample::compact(edge, interior, None))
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
        &[(HISTORY, states)],
        &HistoryDraft::default(),
        &[MODEL_BLOB],
        recipe_name(recipe, tokens, locus),
    )
}

fn recipe_name(
    recipe: ConstructionRecipeKind,
    tokens: &[&str],
    locus: DatumLocus,
) -> DatumInputName {
    DatumInputName::Recipe(DatumRecipe {
        kind: recipe,
        references: tokens
            .iter()
            .map(|token| unlocated_recipe_reference(1, token, 301, &[]))
            .collect(),
        locus,
    })
}

fn read_among(
    kind: DesignFeatureKind,
    histories: &[(&str, Vec<(i64, AsmHistoricalTopology)>)],
    scope_histories: &HistoryDraft,
    model_blobs: &[&str],
    name: DatumInputName,
) -> Vec<DesignDatumInput> {
    let mut feature = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#1"),
        DesignFeatureKind::Extrude,
        1,
    )
    .unwrap();
    feature
        .try_edit(|draft| draft.history_state_id = Some(4))
        .unwrap();
    let datum =
        DesignParameterScope::try_empty(&format!("{STREAM}:design-parameter-scope#2"), kind, 2)
            .unwrap();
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
            name,
        }],
        crate::design::test_support::order_of(&[authored_timeline(STREAM, &[1, 2])]),
        &histories,
        scope_histories,
        &model_blobs
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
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
        sketch_scope_record_index: None,
        position: None,
    }]
}

#[test]
fn a_sketch_plane_input_keeps_the_scope_of_its_sketch() {
    let inputs = read_among(
        DesignFeatureKind::WorkAxis,
        &[(HISTORY, vec![(4, state())])],
        &HistoryDraft::default(),
        &[MODEL_BLOB],
        DatumInputName::SketchPlane(77),
    );
    assert_eq!(
        inputs,
        [DesignDatumInput {
            record_index: RECORD,
            sketch_scope_record_index: Some(77),
            ..DesignDatumInput::default()
        }]
    );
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

/// The faces 10, 11 and 12 share a plane and the name "6"; 13 is the neighbour
/// "5" of 11.
fn split_state() -> AsmHistoricalTopology {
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
    topology
}

#[test]
fn the_own_name_of_a_split_face_does_not_count_for_a_piece_beside_another() {
    let topology = split_state();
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

#[test]
fn a_datum_selects_in_the_history_of_the_feature_before_it() {
    let bound = crate::test_support::history::drafted_histories([(
        format!("{STREAM}:design-parameter-scope#1"),
        "f3d:own".to_owned(),
    )]);
    let own = ("f3d:own", vec![(4, state())]);
    let repeated = ("f3d:other", vec![(4, state()), (4, state())]);
    let single = ("f3d:other", vec![(4, state())]);
    for (other, scope_histories, selected) in [
        (&repeated, HistoryDraft::default(), true),
        (&single, bound, true),
        (&single, HistoryDraft::default(), false),
    ] {
        let inputs = read_among(
            DesignFeatureKind::CoordinateSystem,
            &[own.clone(), other.clone()],
            &scope_histories,
            &[],
            recipe_name(
                ConstructionRecipeKind::Vertex,
                &["6", "2", "5"],
                DatumLocus::Point(CORNER),
            ),
        );
        let [input] = inputs.as_slice() else {
            panic!("one input");
        };
        assert_eq!(input.entity.is_some(), selected);
    }
}

fn point_limit(bound: Option<&str>, tokens: &[&str], reference: i64) -> DesignDatumInput {
    let mut extrude = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#1"),
        DesignFeatureKind::Extrude,
        1,
    )
    .unwrap();
    let DesignScopePayloadMut::Extrude(payload) = extrude.payload_mut() else {
        panic!("an Extrude scope")
    };
    *payload = Some(DesignExtrudeScope {
        extrude_prologue: Some(crate::test_support::extrusion::prologue(
            DesignExtrudeExtent::OneSidedToFace,
            DesignExtrudeStart::ProfilePlane,
        )),
        ..DesignExtrudeScope::default()
    });
    extrude
        .try_edit(|draft| {
            draft.history_state_id = Some(5);
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let scope_histories = crate::test_support::history::drafted_histories(
        bound.map(|history| (extrude.id.clone(), history.to_owned())),
    );
    let mut before = state();
    let mut tags = before.persistent_subentity_tags.to_vec();
    for tag in &mut tags {
        tag.design_references = vec![reference].into();
    }
    before.persistent_subentity_tags = tags.into();
    let states = |id: &str, before: AsmHistoricalTopology| {
        let result = AsmDeltaState {
            next_ref: Some(4),
            ..delta_state(format!("{id}:state#5"), id, 5)
        };
        let input = delta_state(format!("{id}:state#4"), id, 4);
        let states = vec![
            (result, Some(AsmHistoricalTopology::default()), Vec::new()),
            (input, Some(before), Vec::new()),
        ];
        history(id.to_owned(), 0, None, false, states)
    };
    let histories = [
        states("f3d:own", before.clone()),
        states("f3d:other", before),
    ];
    let mut scopes = vec![extrude];
    bind(
        &mut scopes,
        vec![DatumInputPick {
            scope: 0,
            record_index: RECORD,
            name: DatumInputName::Recipe(DatumRecipe {
                kind: ConstructionRecipeKind::Vertex,
                references: tokens
                    .iter()
                    .map(|token| unlocated_recipe_reference(1, token, reference, &[]))
                    .collect(),
                locus: DatumLocus::Unplaced,
            }),
        }],
        crate::design::test_support::order_of(&[authored_timeline(STREAM, &[1])]),
        &histories,
        &scope_histories,
        &[],
    )
    .unwrap();
    let [input]: [DesignDatumInput; 1] = scopes.remove(0).datum_inputs.try_into().unwrap();
    input
}

#[test]
fn a_point_limit_is_the_common_vertex_of_its_names_before_the_extrude() {
    for reference in [301, -5] {
        let input = point_limit(Some("f3d:own"), &["6", "2", "5"], reference);
        let [vertex]: [DesignDatumInput; 1] = entity(DesignDatumEntityKind::Vertex, 40, false)
            .try_into()
            .unwrap();
        assert_eq!(
            input,
            DesignDatumInput {
                position: FinitePoint3::new(CORNER),
                ..vertex
            }
        );
    }
}

#[test]
fn a_point_limit_without_one_common_vertex_in_its_own_history_is_unresolved() {
    for (bound, tokens) in [
        (Some("f3d:own"), &["6", "5"][..]),
        (Some("f3d:own"), &["6", "2", "9"]),
        (None, &["6", "2", "5"]),
    ] {
        let input = point_limit(bound, tokens, 301);
        assert_eq!(input.record_index, RECORD);
        assert_eq!((input.entity, input.position), (None, None), "{tokens:?}");
    }
}

const RADIUS: f64 = 5.0;

/// The faces of the shared topology: 10 with the outward normal -z, 11 with +z, and the
/// cylinder 12 with its outward normal away from its axis.
fn faced_state() -> AsmHistoricalTopology {
    let mut topology = state();
    let plane = || {
        HistoricalFaceSurface::Plane(
            PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), Z, X).unwrap(),
        )
    };
    let cylinder =
        HistoricalFaceSurface::Cylinder(CylinderSurface::try_new(CORNER, X, Y, RADIUS).unwrap());
    topology.face_samples = [
        (10, plane(), true),
        (11, plane(), false),
        (12, cylinder, false),
    ]
    .map(|(face, surface, reversed)| AsmHistoricalFaceSample {
        face,
        surface,
        reversed,
    })
    .to_vec()
    .into();
    topology
}

fn facing(point: Point3, normal: Vector3, sole: bool) -> DatumLocus {
    DatumLocus::Facing {
        point,
        normal: UnitVector3::normalized(normal).unwrap(),
        sole,
    }
}

fn target(
    topology: AsmHistoricalTopology,
    names: &[&str],
    locus: DatumLocus,
) -> Vec<DesignDatumInput> {
    read(
        DesignFeatureKind::Decal,
        topology,
        ConstructionRecipeKind::Face,
        names,
        locus,
    )
}

fn body_target(
    topology: AsmHistoricalTopology,
    reference: i64,
    locus: DatumLocus,
) -> Vec<DesignDatumInput> {
    read_among(
        DesignFeatureKind::Decal,
        &[(HISTORY, vec![(4, topology)])],
        &HistoryDraft::default(),
        &[MODEL_BLOB],
        DatumInputName::Body(DatumBody {
            design_references: vec![reference],
            locus,
        }),
    )
}

#[test]
fn a_whole_body_target_selects_the_face_that_holds_the_centre_with_its_normal() {
    let at = |point, normal| body_target(faced_state(), 301, facing(point, normal, true));
    let face = |slot| entity(DesignDatumEntityKind::Face, slot, false);
    let down = Z.scale(-1.0);
    assert_eq!(at(CORNER, Z), face(11));
    assert_eq!(at(CORNER, down), face(10), "a reversed face faces down");
    assert!(at(CORNER, Y).is_empty());
    assert!(at(Point3::new(40.0, 30.0, 0.001), Z).is_empty());
    let on_chord = |part: f64| Point3::new(45.0, 30.0 + RADIUS * part, 0.0);
    assert_eq!(at(on_chord(1.0), Y), face(12));
    assert!(at(on_chord(1.0), Y.scale(-1.0)).is_empty());
    assert_eq!(at(on_chord(0.995), Y), face(12));
    assert!(at(on_chord(0.98), Y).is_empty());
    assert!(at(on_chord(1.001), Y).is_empty());
    assert!(body_target(faced_state(), 302, facing(CORNER, Z, true)).is_empty());
}

#[test]
fn a_target_in_a_blob_outside_the_model_stays_unresolved() {
    let selects = |kind, blob: &str, model_blobs: &[&str]| {
        let history = format!("f3d:Breps.BlobParts/{blob}:asm-history#1");
        let name = DatumInputName::Body(DatumBody {
            design_references: vec![301],
            locus: facing(CORNER, Z, true),
        });
        let histories = [(history.as_str(), vec![(4, faced_state())])];
        let inputs = read_among(
            kind,
            &histories,
            &HistoryDraft::default(),
            model_blobs,
            name,
        );
        inputs.iter().any(|input| input.entity.is_some())
    };
    let decal = |blob, model_blobs: &[&str]| selects(DesignFeatureKind::Decal, blob, model_blobs);
    assert!(decal("BREP.model.smbh", &["BREP.model.smbh"]));
    assert!(decal("BREP.a%2520b.smbh", &["BREP.a%20b.smbh"]));
    for other in ["BREP.other.smbh", "other.smbh"] {
        assert!(!decal(other, &["BREP.model.smbh"]), "{other}");
        assert!(!decal(other, &["model.smbh"]), "{other}");
        assert!(!decal(other, &[]), "{other}");
        assert!(!decal(other, &["BREP.a.smbh", "BREP.b.smbh"]), "{other}");
        assert!(decal(other, &["BREP.model.smbh", other]), "{other}");
    }
    let axis = DesignFeatureKind::WorkAxis;
    assert!(selects(axis, "BREP.other.smbh", &["BREP.model.smbh"]));
}

#[test]
fn a_target_on_the_wall_of_a_hole_faces_the_axis() {
    let mut topology = faced_state();
    let mut samples = topology.face_samples.to_vec();
    samples[2].reversed = true;
    topology.face_samples = samples.into();
    let wall = Point3::new(45.0, 30.0 + RADIUS, 0.0);
    let at = |normal| body_target(topology.clone(), 301, facing(wall, normal, true));
    assert_eq!(
        at(Y.scale(-1.0)),
        entity(DesignDatumEntityKind::Face, 12, false)
    );
    assert!(at(Y).is_empty());
}

#[test]
fn a_whole_body_target_with_two_faces_at_the_centre_stays_unresolved() {
    let mut topology = faced_state();
    let mut samples = topology.face_samples.to_vec();
    samples[0].reversed = false;
    topology.face_samples = samples.into();
    assert!(body_target(topology, 301, facing(CORNER, Z, true)).is_empty());
}

#[test]
fn a_recipe_target_takes_the_named_face_that_holds_the_centre() {
    let mut topology = faced_state();
    topology.persistent_subentity_tags = vec![tag("6", 10), tag("6", 11), tag("5", 12)].into();
    assert_eq!(
        target(topology, &["6"], facing(CORNER, Z, true)),
        entity(DesignDatumEntityKind::Face, 11, false)
    );
}

#[test]
fn of_several_named_faces_at_the_centre_a_recipe_target_takes_the_one_with_named_neighbours() {
    let mut topology = split_state();
    let sample = |face| AsmHistoricalFaceSample {
        face,
        surface: HistoricalFaceSurface::Plane(
            PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), Z, X).unwrap(),
        ),
        reversed: false,
    };
    topology.face_samples = [10, 11, 12].map(sample).to_vec().into();
    let select =
        |names, normal, sole| target(topology.clone(), names, facing(CORNER, normal, sole));
    let ranked = entity(DesignDatumEntityKind::Face, 11, true);
    assert_eq!(select(&["6", "5"], Z, true), ranked);
    assert!(select(&["6"], Z, true).is_empty());
    assert_eq!(
        select(&["6", "5"], Y, false),
        ranked,
        "the names alone select in the same way"
    );
    assert!(select(&["6"], Y, false).is_empty());
    assert!(select(&["6", "5"], Y, true).is_empty());
}

#[test]
fn a_recipe_target_away_from_the_centre_is_read_by_its_names_beside_another_target() {
    let aside = |sole| target(faced_state(), &["5"], facing(CORNER, Z, sole));
    assert_eq!(
        aside(false),
        entity(DesignDatumEntityKind::Face, 12, true),
        "another target can hold the centre"
    );
    assert!(
        aside(true).is_empty(),
        "the placement contradicts the sole target"
    );
}

#[test]
fn a_sole_recipe_target_on_a_surface_that_is_not_compared_is_read_by_its_names() {
    let mut topology = faced_state();
    let mut samples = topology.face_samples.to_vec();
    samples[2].surface =
        HistoricalFaceSurface::Sphere(SphereSurface::try_new(CORNER, Z, X, RADIUS).unwrap());
    topology.face_samples = samples.into();
    assert_eq!(
        target(topology, &["5"], facing(CORNER, Z, true)),
        entity(DesignDatumEntityKind::Face, 12, true)
    );
}

#[test]
fn a_sole_recipe_target_leaves_out_the_named_planes_that_the_placement_contradicts() {
    let mut topology = faced_state();
    let mut samples = topology.face_samples.to_vec();
    samples[2].surface =
        HistoricalFaceSurface::Sphere(SphereSurface::try_new(CORNER, Z, X, RADIUS).unwrap());
    topology.face_samples = samples.into();
    topology.persistent_subentity_tags = vec![tag("6", 11), tag("6", 12)].into();
    let above = Point3::new(40.0, 30.0, 50.0);
    let select = |sole| target(topology.clone(), &["6"], facing(above, Z, sole));
    assert_eq!(select(true), entity(DesignDatumEntityKind::Face, 12, true));
    assert!(select(false).is_empty());
}

#[test]
fn a_target_agrees_up_to_each_limit_of_the_placement() {
    let at =
        |point, normal| !body_target(faced_state(), 301, facing(point, normal, true)).is_empty();
    let tilted = |axis: Vector3, sine: f64| axis + X.scale(sine);
    let wall = |radius: f64| Point3::new(45.0, 30.0 + radius, 0.0);
    for (part, agrees) in [(0.9, true), (1.1, false)] {
        for side in [-1.0, 1.0] {
            let height = side * part * 1.0e-5;
            assert_eq!(at(Point3::new(40.0, 30.0, height), Z), agrees, "{height}");
            let sine = side * part * 4.5e-5;
            assert_eq!(at(CORNER, tilted(Z, sine)), agrees, "{sine}");
            assert_eq!(at(wall(RADIUS), tilted(Y, sine)), agrees, "{sine}");
        }
        assert_eq!(at(wall(RADIUS + part * 1.0e-5), Y), agrees);
        assert_eq!(at(wall(RADIUS * (1.0 - part * 0.01)), Y), agrees);
    }
}

#[test]
fn datum_face_normal_and_on_line_direction_tolerances_are_symmetric() {
    for (angle, expected_non_empty) in [(1.0e-5_f64, true), (1.0e-4_f64, false)] {
        let tilted_from_z = Vector3::new(angle.sin(), 0.0, angle.cos());
        let tilted_from_x = Vector3::new(angle.cos(), 0.0, angle.sin());
        let normal_hit = read(
            DesignFeatureKind::WorkAxis,
            state(),
            ConstructionRecipeKind::Face,
            &["6"],
            DatumLocus::Normal(CORNER, tilted_from_z),
        );
        let line_hit = read(
            DesignFeatureKind::WorkAxis,
            state(),
            ConstructionRecipeKind::Face,
            &["6"],
            DatumLocus::Line(CORNER, tilted_from_x),
        );
        assert_eq!(
            !normal_hit.is_empty(),
            expected_non_empty,
            "angle={angle} normal={normal_hit:?}"
        );
        assert_eq!(
            !line_hit.is_empty(),
            expected_non_empty,
            "angle={angle} line={line_hit:?}"
        );
    }
}

/// The faces of the shared topology, each with the name "6" of the Design
/// reference `reference`, on `surfaces`.
fn named_rounds(surfaces: [HistoricalFaceSurface; 3], reference: i64) -> AsmHistoricalTopology {
    let mut topology = state();
    topology.persistent_subentity_tags = [10, 11, 12]
        .map(|face| crate::test_support::history::face_name_tag(face, "6", &[reference]))
        .to_vec()
        .into();
    topology.face_samples = (10..)
        .zip(surfaces)
        .map(|(face, surface)| AsmHistoricalFaceSample {
            face,
            surface,
            reversed: false,
        })
        .collect::<Vec<_>>()
        .into();
    topology
}

#[test]
fn a_centre_is_that_of_the_one_named_torus_or_sphere_around_it() {
    let beside = Point3::new(40.0, 30.0, 4.0);
    let torus = |center| {
        HistoricalFaceSurface::Torus(TorusSurface::try_new(center, Z, X, 6.0, 2.0).unwrap())
    };
    let sphere = |center| {
        HistoricalFaceSurface::Sphere(SphereSurface::try_new(center, Z, X, RADIUS).unwrap())
    };
    let plane = || HistoricalFaceSurface::Plane(PlaneSurface::try_new(CORNER, Z, X).unwrap());
    for (case, surfaces, selected) in [
        ("torus", [plane(), torus(CORNER), torus(beside)], Some(11)),
        (
            "sphere",
            [plane(), sphere(beside), sphere(CORNER)],
            Some(12),
        ),
        ("none", [plane(), torus(beside), sphere(beside)], None),
        ("two", [plane(), torus(CORNER), sphere(CORNER)], None),
    ] {
        for reference in [301, -5] {
            let inputs = read_among(
                DesignFeatureKind::WorkPoint,
                &[(
                    HISTORY,
                    vec![(4, named_rounds(surfaces.clone(), reference))],
                )],
                &HistoryDraft::default(),
                &[MODEL_BLOB],
                DatumInputName::Recipe(DatumRecipe {
                    kind: ConstructionRecipeKind::Face,
                    references: vec![unlocated_recipe_reference(1, "6", reference, &[])],
                    locus: DatumLocus::Center(CORNER),
                }),
            );
            let expected = selected.map_or_else(Vec::new, |slot| {
                entity(DesignDatumEntityKind::Face, slot, false)
            });
            assert_eq!(inputs, expected, "{case} {reference}");
        }
    }
}
