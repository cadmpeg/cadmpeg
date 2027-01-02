// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Unstated;

use super::*;

const FLANGE: u32 = 33;
const HEM: u32 = 35;
const BEND: u32 = 36;
const STAMP: u32 = 77;
const LENGTH: f64 = 6.0;
const GAP: f64 = 1.0;

fn stated(id: &str, value: f64, angle: i32) -> DesignParameter {
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": id,
        "scope": "sldprt:model:product-definition#root",
        "name": "D",
        "kind": {"kind": "quantity", "value": {"length": 1 - angle, "mass": 0, "angle": angle, "time": 0}},
        "definition": {"kind": "expression", "value": {"kind": "neutral",
            "value": {"text": "1", "refs": [], "measures": []}}},
        "value": {"kind": "number", "value": value},
        "native_options": {},
        "source_settings": {},
    }))
    .expect("a design parameter")
}

/// The cube of the shared example, whose first face is carried by a cylinder
/// of `radius` about the x axis.
pub(super) fn cube_with_fold(radius: f64) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    let carrier = ir.geometry.faces[0].surface.clone();
    let surface = ir
        .geometry
        .surfaces
        .iter_mut()
        .find(|surface| surface.id == carrier)
        .expect("the face's surface");
    surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            radius,
        )
        .expect("a cylinder"),
    ));
    ir
}

fn edge() -> Edge {
    let face = |local| MadeFace {
        code: None,
        producer: FLANGE,
        stamp: STAMP,
        local,
    };
    Edge {
        faces: [face(3), face(0)],
        path: "sldprt:synthetic:3,0".into(),
    }
}

/// The values of the stored list of the flange's face beside the picked edge.
const BESIDE: [u32; 6] = [40, FLANGE, STAMP, 0, 0, 0];

/// Type the hem of a sheet of a wall, a flange, a hem and its bend. The bend
/// has the inner radius `radius` in metres and the angle `angle`, and in the
/// final body its cylinder of the radius `cylinder` meets the flange's face
/// beside the picked edge. The design names the edges of a walked chain `picks`.
fn typed_hem(
    radius: f64,
    angle: f64,
    cylinder: f64,
    edges: Edges,
    picks: Option<Vec<Picked>>,
) -> (FeatureOperation, Option<Unstated>, Vec<LossNote>, FeatureId) {
    let own = [(LENGTH_NAME, LENGTH, 0), (GAP_NAME, GAP, 0)];
    typed_with(own, radius, angle, cylinder, edges, picks)
}

/// The same with the own dimensions `own` of the hem: the name, the value and the angle dimension.
fn typed_with(
    own: [(&str, f64, i32); 2],
    radius: f64,
    angle: f64,
    cylinder: f64,
    edges: Edges,
    picks: Option<Vec<Picked>>,
) -> (FeatureOperation, Option<Unstated>, Vec<LossNote>, FeatureId) {
    let dimensions = own
        .map(|(name, value, _)| format!(r#"<Dimension Name="{name}">{value}</Dimension>"#))
        .concat();
    let keywords = format!(
        r#"<Keywords Name="Bracket">
        <Feature Name="Edge" Type="Edge-Flange" id="33"/>
        <Feature Name="Hem" Type="Hem" id="35">{dimensions}</Feature>
        <Feature Name="Bend" Type="HemBend" id="36"/>
    </Keywords>"#
    );
    let ir = super::super::tests::part_with_history(keywords.as_bytes(), &[]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let mut timeline = super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let at = |source: u32| {
        let record = native
            .feature_histories
            .iter()
            .flat_map(|history| &history.features)
            .find(|record| record.source_value() == Some(source))
            .expect("a record");
        position(&timeline.features, &record.id).expect("a feature")
    };
    let (flange, hem) = (at(FLANGE), at(HEM));
    let record = |at: usize| {
        timeline.features[at]
            .native_ref
            .as_ref()
            .expect("a record")
            .to_string()
    };
    let hems = [Hem {
        feature: record(hem),
        fold: Some(Fold {
            bend: record(at(BEND)),
            source: BEND,
            radius,
            angle,
        }),
        edges,
    }];
    let hem_id = timeline.features[hem].id.clone();
    let parameters = own.map(|(name, value, angle)| {
        let parameter = entries.owned(&hem_id, name).expect("a dimension");
        stated(parameter.as_str(), value, angle)
    });
    let solid = cube_with_fold(cylinder);
    let brep = TopologyRecords::new(&solid.geometry);
    let fold_face = solid.geometry.faces[0].id.clone();
    let beside = solid
        .geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .find(|face| *face != fold_face && adjacent(&brep, face, &[&fold_face]))
        .expect("a neighbour");
    let identities = [
        NativeIdentity {
            target: fold_face,
            values: vec![48, BEND, STAMP, 0, 1, 0],
        },
        NativeIdentity {
            target: beside,
            values: BESIDE.to_vec(),
        },
    ];
    let flange_id = timeline.features[flange].id.clone();
    let picked = picks
        .map(|picks| (timeline.features[hem].id.clone(), picks))
        .into_iter()
        .collect();
    let names = Names::new(
        crate::design_v11::names::Persistent {
            faces: &identities,
            wrapped: &[],
            bodies: &[],
        },
        &native.feature_histories,
        &std::collections::HashMap::new(),
    );
    let notes = project(
        &mut timeline.features,
        &brep,
        &Inputs {
            hems: &hems,
            edges: &picked,
            names: &names,
            histories: &native.feature_histories,
            parameters: &parameters,
            entries: &entries,
            identities: &identities,
            sketches: Sketches {
                base_flanges: &[],
                entities: &[],
                stated: &crate::design_read::DesignRead::default(),
            },
        },
    );
    let feature = timeline.features.swap_remove(hem);
    (
        feature.definition.operation,
        feature.unstated,
        notes,
        flange_id,
    )
}

fn hem_of(operation: &FeatureOperation) -> &HemOperation {
    let FeatureOperation::SheetMetal(sheet) = operation else {
        panic!("sheet metal: {operation:?}")
    };
    let SheetMetalKind::Hem(hem) = &sheet.kind else {
        panic!("a hem: {sheet:?}")
    };
    hem
}

#[test]
fn a_half_turn_of_half_the_gap_is_a_flat_or_open_hem() {
    let (operation, unstated, notes, flange) = typed_hem(0.0005, PI, 0.5, Edges::One(edge()), None);
    let hem = hem_of(&operation);
    assert!(matches!(
        hem.form,
        HemForm::FlatOrOpen {
            length: Some(Dimension::Parameter(_)),
            length_basis: Some(HemLengthBasis::OuterApex),
            gap: Some(Dimension::Parameter(_)),
        }
    ));
    assert_eq!(hem.side, Some(HemSide::SelectedEdgeFace));
    assert_eq!(hem.position, None);
    let Picks::Named(picks) = &hem.edges.picks else {
        panic!("a named edge")
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(flange))
        }
    );
    assert_eq!(unstated, Some(Unstated::Members));
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code, SldprtLossCode::DesignSheetHemUnread.kind());
    assert!(notes[0].message.contains("(place against the edge)"));
}

#[test]
fn the_outer_cylinder_on_the_picked_face_folds_the_hem_over_the_other_face() {
    let (operation, ..) = typed_hem(0.0005, PI, 2.5, Edges::One(edge()), None);
    assert_eq!(hem_of(&operation).side, Some(HemSide::OppositeFace));
}

#[test]
fn a_hem_whose_edge_is_not_read_states_neither_edge_nor_side() {
    let (operation, _, notes, _) = typed_hem(0.0005, PI, 0.5, Edges::Unread, None);
    let hem = hem_of(&operation);
    assert_eq!(hem.edges.picks, Picks::Unread);
    assert_eq!(hem.side, None);
    assert!(notes[0].message.contains("(edge and place against it)"));
}

#[test]
fn another_angle_or_another_radius_leaves_the_hem_native() {
    for (radius, angle, why) in [
        (0.0005, 3.5, "its bend is no half turn"),
        (0.001, PI, "the radius of its bend is not half its gap"),
    ] {
        let (operation, unstated, notes, _) =
            typed_hem(radius, angle, 0.5, Edges::One(edge()), None);
        assert!(matches!(operation, FeatureOperation::Native { .. }));
        assert_eq!(unstated, None);
        assert_eq!(notes.len(), 1);
        assert!(notes[0].message.contains(why), "{}", notes[0].message);
    }
}

/// An edge between the flange's face `first` and another face of the flange
/// that the final body does not hold.
fn walked_edge(first: [u32; 6]) -> WalkedEntity {
    let other = vec![74, FLANGE, STAMP, 0, 9];
    WalkedEntity::Edge(vec![first.to_vec(), other])
}

fn pick(index: i64) -> Picked {
    let mut picked = Picked::new(PickTarget::Native { within: None });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Integers(vec![index]),
    });
    picked
}

#[test]
fn a_hem_picks_every_edge_that_its_walked_chain_names() {
    let chain = vec![Some(walked_edge(BESIDE)), Some(walked_edge(BESIDE))];
    let picks = vec![pick(1), pick(2)];
    let (operation, unstated, notes, _) =
        typed_hem(0.0005, PI, 0.5, Edges::Walked(chain), Some(picks.clone()));
    let hem = hem_of(&operation);
    let Picks::Named(named) = &hem.edges.picks else {
        panic!("two named edges")
    };
    assert_eq!(named.as_slice(), picks);
    assert_eq!(hem.side, Some(HemSide::SelectedEdgeFace));
    assert_eq!(unstated, Some(Unstated::Members));
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code, SldprtLossCode::DesignSheetHemUnread.kind());
}

#[test]
fn one_edge_without_a_name_leaves_every_edge_of_the_hem_unread() {
    for chain in [
        vec![Some(walked_edge(BESIDE)), None],
        vec![
            Some(walked_edge(BESIDE)),
            Some(walked_edge([40, 999, STAMP, 0, 0, 0])),
        ],
    ] {
        let (operation, unstated, notes, _) =
            typed_hem(0.0005, PI, 0.5, Edges::Walked(chain), None);
        let hem = hem_of(&operation);
        assert_eq!(hem.edges.picks, Picks::Unread);
        assert_eq!(hem.side, None);
        assert_eq!(unstated, Some(Unstated::Members));
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].code, SldprtLossCode::DesignSheetHemUnread.kind());
    }
}

#[test]
fn a_hem_with_an_edge_whose_side_is_not_known_states_its_edges_and_no_side() {
    let beside_no_kept_face = walked_edge([40, FLANGE, STAMP, 0, 5, 0]);
    let chain = vec![Some(walked_edge(BESIDE)), Some(beside_no_kept_face)];
    let picks = vec![pick(1), pick(2)];
    let (operation, _, notes, _) =
        typed_hem(0.0005, PI, 0.5, Edges::Walked(chain), Some(picks.clone()));
    let hem = hem_of(&operation);
    let Picks::Named(named) = &hem.edges.picks else {
        panic!("two named edges")
    };
    assert_eq!(named.as_slice(), picks);
    assert_eq!(hem.side, None);
    assert_eq!(notes[0].code, SldprtLossCode::DesignSheetHemUnread.kind());
}

#[test]
fn a_chain_that_names_one_edge_twice_leaves_the_edges_unread() {
    let chain = vec![Some(walked_edge(BESIDE)), Some(walked_edge(BESIDE))];
    let picks = vec![pick(1), pick(1)];
    let (operation, _, notes, _) = typed_hem(0.0005, PI, 0.5, Edges::Walked(chain), Some(picks));
    assert_eq!(hem_of(&operation).edges.picks, Picks::Unread);
    assert_eq!(notes[0].code, SldprtLossCode::DesignSheetHemUnread.kind());
}

#[test]
fn the_length_and_the_gap_of_a_hem_are_lengths() {
    let keywords = br#"<Keywords Name="Bracket"><Feature Name="Hem" Type="Hem" id="35">
        <Dimension Name="D7">6</Dimension><Dimension Name="D8">1</Dimension>
    </Feature></Keywords>"#;
    let ir = super::super::tests::part_with_history(keywords, &[]);
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let histories = &native.feature_histories;
    let timeline = super::super::tree::timeline(histories).unwrap();
    let entries = Entries::new(histories, histories, &timeline).unwrap();
    let hems = [Hem {
        feature: histories[0].features[0].id.clone(),
        fold: None,
        edges: Edges::Unread,
    }];
    assert_eq!(lengths(&hems, &timeline, &entries).len(), 2);
}

/// The cylinder of radius 10 of the cube touches one of its planes and ends at another.
#[test]
fn a_hem_of_a_radius_and_an_angle_with_a_free_end_is_rolled() {
    let own = [(RADIUS_NAME, 10.0, 0), (ANGLE_NAME, 4.8, 1)];
    let (operation, ..) = typed_with(own, 0.01, 4.8, 10.0, Edges::One(edge()), None);
    assert!(matches!(
        hem_of(&operation).form,
        HemForm::Rolled {
            radius: Some(Dimension::Parameter(_)),
            angle: Some(Dimension::Parameter(_)),
        }
    ));
}

#[test]
fn a_hem_without_a_free_end_or_of_other_values_than_its_bend_stays_native() {
    for (own_radius, radius, angle, cylinder) in [
        (5.0, 0.005, 4.8, 5.0),
        (10.0, 0.01, 4.0, 10.0),
        (5.0, 0.01, 4.8, 10.0),
    ] {
        let own = [(RADIUS_NAME, own_radius, 0), (ANGLE_NAME, 4.8, 1)];
        let (operation, ..) = typed_with(own, radius, angle, cylinder, Edges::One(edge()), None);
        assert!(matches!(operation, FeatureOperation::Native { .. }));
    }
}

#[test]
fn the_class_of_a_face_beside_the_edge_selects_it() {
    let solid = cube_with_fold(1.0);
    let list = |code: u32, at: usize| NativeIdentity {
        target: solid.geometry.faces[at].id.clone(),
        values: vec![code, FLANGE, STAMP, 0, 5],
    };
    let identities = [list(74, 1), list(78, 2)];
    let face = |code| MadeFace {
        code,
        producer: FLANGE,
        stamp: STAMP,
        local: 5,
    };
    assert_eq!(face_of(&identities, face(None)), None);
    assert_eq!(
        face_of(&identities, face(Some(78))),
        Some(&identities[1].target)
    );
}
