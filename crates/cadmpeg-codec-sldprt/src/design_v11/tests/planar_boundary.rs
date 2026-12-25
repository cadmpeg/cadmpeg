// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::{Feature, FeatureOperation as Operation};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::ops::surface::PatchBounds;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_test_support::ids::mint;

use super::dressup::dressed;
use super::{noted, objects, part_with_history, timeline_feature, typed_timeline_with_read};
use crate::carchive::reader::WalkedEntity;
use crate::loss::SldprtLossCode;
use crate::records::{
    FeatureInputComponentPathEntry, FeatureInputEdgeSelection, FeatureInputLane,
    FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind,
};
use crate::resolved_features::profiles::ExactProfiles;
use crate::test_support::hops::EdgeLane;

/// The two defining component paths of a planar surface, on the entities 4 and
/// 9.
fn defining_paths(lane: &mut FeatureInputLane, record: &str) {
    for (ordinal, local_id) in [(0u32, 4u32), (1, 9)] {
        lane.surface_selections.push(FeatureInputSurfaceSelection {
            id: format!("face-{ordinal}"),
            parent: "lane".into(),
            ordinal,
            offset: u64::from(ordinal),
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: "name".into(),
            feature_ref: record.into(),
            producer_feature_refs: Vec::new(),
            terminal_feature_ref: None,
            components: vec![FeatureInputComponentPathEntry {
                instance: Some(1),
                type_signature: [0; 12].into(),
                local_id: Some(local_id),
            }],
        });
    }
}

/// The edge selection of a planar surface, on the edge 4.
fn stored_edge(lane: &mut FeatureInputLane, record: &str) {
    lane.edge_selections.push(FeatureInputEdgeSelection {
        id: "edge-0".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        object_name_ref: "name".into(),
        feature_ref: record.into(),
        local_edge_ids: vec![4],
        components: Vec::new(),
        references: Vec::new(),
        producer_feature_refs: Vec::new(),
        terminal_feature_ref: None,
        mark_reference: false,
    });
}

/// The boundary of the patch `feature` names, each pick by the last segment of
/// its native path.
fn boundary(feature: &Feature) -> Vec<String> {
    let Operation::Patch(patch) = &feature.definition.operation else {
        panic!("expected patch")
    };
    let PatchBounds::Loops { outer, .. } = &patch.bounds else {
        panic!("expected loops")
    };
    let [edge] = outer.as_slice() else {
        panic!("one boundary")
    };
    let Picks::Named(picks) = &edge.curve.picks else {
        panic!("the boundary is named")
    };
    picks
        .as_slice()
        .iter()
        .map(
            |pick| match &pick.native.as_ref().expect("a native name").value {
                NativeNameValue::Text(path) => path.as_str().rsplit(':').next().unwrap().to_owned(),
                other => panic!("text path, got {other:?}"),
            },
        )
        .collect()
}

#[test]
fn a_planar_surface_binds_the_two_face_paths_it_stores() {
    dressed(
        ("Feature", "moPlanarSurface_c"),
        &[],
        |record| {
            let mut lane = EdgeLane::new().lane();
            defining_paths(&mut lane, record);
            vec![lane]
        },
        |feature, _, typed| {
            assert_eq!(boundary(feature), ["4", "9"]);
            let unread = noted(&typed.operations, SldprtLossCode::DesignOperandUnread);
            assert!(unread
                .is_none_or(|note| { !note.message.contains("the boundary of a planar surface") }));
            let charge = noted(
                &typed.operations,
                SldprtLossCode::DesignPlanarBoundaryDefiningPaths,
            )
            .expect("the boundary pair is charged");
            assert!(charge.message.contains(feature.id.as_str()));
            assert_eq!(feature.name.as_deref(), Some("Edge1"));
        },
    );
}

#[test]
fn a_planar_surface_whose_record_states_edges_takes_them_as_its_boundary() {
    dressed(
        ("Feature", "moPlanarSurface_c"),
        &[],
        |record| {
            let mut lane = EdgeLane::new().lane();
            defining_paths(&mut lane, record);
            stored_edge(&mut lane, record);
            vec![lane]
        },
        |feature, _, typed| {
            assert_eq!(boundary(feature), ["4"]);
            assert!(noted(
                &typed.operations,
                SldprtLossCode::DesignPlanarBoundaryDefiningPaths
            )
            .is_none());
        },
    );
}

/// The picks of the boundary of a planar surface whose object holds `entities` and names the
/// features `children`.
fn walked_boundary(
    children: Vec<u32>,
    entities: Vec<Option<WalkedEntity>>,
) -> Option<Vec<PickTarget>> {
    let ir = part_with_history(
        br#"<Keywords Name="Part"><Feature Name="Sheet1" id="7"/><Sketch Name="Sketch1" id="8"/><Feature Name="Block1" id="9"/><Feature Name="Surface1" id="10"/></Keywords>"#,
        &[
            ("moExtruRefSurface_c", "Sheet1", 7),
            ("moProfileFeature_c", "Sketch1", 8),
            ("moSketchBlockInst_c", "Block1", 9),
            ("moPlanarSurface_c", "Surface1", 10),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Surface1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    exact.insert_children(&lane.id, vec![(10, children)]);
    let entities = entities.into_iter().enumerate();
    let entities = entities.map(|(index, entity)| (at + 1 + index, entity));
    exact.insert_entities(&lane.id, entities.collect());
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let datums = crate::resolved_features::datums::Datums::default();
    let histories = &native.feature_histories;
    let lanes = &native.feature_input_lanes;
    let mut read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(histories, &datums, lanes).unwrap(),
        parameters: crate::history::parameters::project_parameters(&ctx, histories).unwrap(),
        ..Default::default()
    };
    let id = mint::<SketchId>("sldprt:model:sketch#test");
    let mut nodes = read.nodes.iter_mut();
    let node = nodes.find(|node| node.name.as_deref() == Some("Sketch1"));
    node.unwrap().role = crate::design_read::nodes::Role::Sketch(Some(id.clone()));
    read.sketches.push(crate::design_read::sketches::Sketch {
        id,
        name: Some("Sketch1".into()),
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::Unresolved {},
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    });
    let (timeline, _, _) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Surface1");
    let Operation::Patch(patch) = &feature.definition.operation else {
        panic!("expected patch")
    };
    let PatchBounds::Loops { outer, .. } = &patch.bounds else {
        panic!("expected loops")
    };
    let [edge] = outer.as_slice() else {
        panic!("one boundary")
    };
    let Picks::Named(picks) = &edge.curve.picks else {
        return None;
    };
    let picks = picks.as_slice().iter();
    Some(picks.map(|pick| pick.target.clone()).collect())
}

/// The object names its sketch as a child. A child of another kind is no sketch.
#[test]
fn a_planar_surface_takes_the_sketch_that_its_object_names() {
    let picks = walked_boundary(vec![9, 8], Vec::new());
    assert!(matches!(picks.as_deref(), Some([PickTarget::Sketch(_)])));
    for children in [Vec::new(), vec![7]] {
        assert_eq!(walked_boundary(children, Vec::new()), None);
    }
}

/// An edge that the walk does not name leaves the whole boundary unread.
#[test]
fn a_planar_surface_takes_the_edges_that_its_object_names() {
    let side = |local: u32| vec![74, 7, 1, 0, local];
    let edge = |local| Some(WalkedEntity::Edge(vec![side(local), side(local + 1)]));
    let picks = walked_boundary(Vec::new(), vec![edge(1), edge(2)]);
    assert_eq!(picks.map(|picks| picks.len()), Some(2));
    assert_eq!(walked_boundary(Vec::new(), vec![edge(1), None]), None);

    // An identity can be that of an edge or that of a face, which bounds nothing by itself.
    let identity = |class: &str| {
        let hop = crate::carchive::reader::WalkedFaceHop {
            class: class.to_owned(),
            fid: 7,
            ts: 1,
            own: 2_u32.to_le_bytes().to_vec(),
            wraps: None,
        };
        Some(WalkedEntity::Identity(Box::new(hop)))
    };
    let picks = walked_boundary(Vec::new(), vec![identity("moStartEdgeIdRep_c")]);
    assert_eq!(picks.map(|picks| picks.len()), Some(1));
    let face = identity("moExtensionSurfIdRep_c");
    assert_eq!(walked_boundary(Vec::new(), vec![face]), None);
}

/// The faces of an edge have a list where its class has a code. A hop that ends with a word that
/// its list does not hold has none, and the edge keeps its name by the class of the hop.
#[test]
fn an_edge_beside_a_derived_face_is_named_with_and_without_a_list() {
    use crate::carchive::reader::WalkedFaceHop;
    use cadmpeg_ir::design::names::TopoName;
    let hop = |local: u32| WalkedFaceHop {
        class: "moFromSktEntSurfIdRep_c".to_owned(),
        fid: 7,
        ts: 1,
        own: local.to_le_bytes().to_vec(),
        wraps: None,
    };
    let edge = |last: u32| {
        let derived = WalkedFaceHop {
            class: "moDerivedSurfIdRep2_c".to_owned(),
            fid: 7,
            ts: 1,
            own: Vec::new(),
            wraps: Some((Box::new(hop(3)), vec![2, last])),
        };
        Some(WalkedEntity::Beside(vec![derived, hop(4)]))
    };
    for last in [0, 1] {
        let picks = walked_boundary(Vec::new(), vec![edge(last)]).expect("the boundary");
        let [PickTarget::Entity(TopoName::Bounded { faces, .. })] = &picks[..] else {
            panic!("one edge between faces")
        };
        assert_eq!(faces.len(), 2);
        let unlisted = format!("{faces:?}").contains("moDerivedSurfIdRep2_c");
        assert_eq!(unlisted, last == 1);
    }
}

/// The history record of a feature without dimensions of its own lists those of its sketch. A
/// dimension that differs is the feature's.
#[test]
fn a_feature_shows_the_dimensions_of_its_sketch() {
    for (shown, free) in [("5mm", false), ("6mm", true)] {
        let history = [
            r#"<Keywords Name="Part"><Sketch Name="Sketch1" id="8"><Dimension Name="D1">5mm</Dimension></Sketch><Feature Name="Surface1" id="10" DissectableChildren="8"><Dimension Name="D1">"#,
            shown,
            "</Dimension></Feature></Keywords>",
        ];
        let ir = part_with_history(
            history.concat().as_bytes(),
            &[
                ("moProfileFeature_c", "Sketch1", 8),
                ("moPlanarSurface_c", "Surface1", 10),
            ],
        );
        let native = crate::test_support::native::sldprt_native(&ir);
        let objects = objects(&native.feature_histories, &native.feature_input_lanes);
        let (_, _, typed) = super::typed_timeline_with(&ir, &native, None, objects);
        let unread = noted(&typed.operations, SldprtLossCode::DesignOperandUnread);
        let unheld = unread.is_some_and(|note| {
            let clause = "a dimension that no operand holds";
            note.message.contains(clause)
        });
        assert_eq!(unheld, free, "{shown}");
    }
}
