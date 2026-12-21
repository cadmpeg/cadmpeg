// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::evaluation::HeldState;
use cadmpeg_ir::design::names::{NameEntry, NativeName, NativeNameValue};
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::topology::LoopBoundary;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_test_support::design::{
    circle, cube, feature_id, frame, line, polygon, push_extrusion, push_sketch,
};

use super::Caps;

/// The faces of the 10 mm cube whose vertices all lie at height `z`.
fn faces_at(ir: &cadmpeg_ir::document::CadIr, z: f64) -> Vec<FaceId> {
    let geometry = &ir.geometry;
    let points = geometry
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect::<HashMap<_, _>>();
    let vertex_z = geometry
        .vertices
        .iter()
        .map(|vertex| (&vertex.id, points[&vertex.point].z))
        .collect::<HashMap<_, _>>();
    let edges = geometry
        .edges
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<HashMap<_, _>>();
    let coedges = geometry
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, &coedge.edge))
        .collect::<HashMap<_, _>>();
    let mut at = HashSet::new();
    let mut off = HashSet::new();
    for record in &geometry.loops {
        let LoopBoundary::Ring(ring) = &record.boundary else {
            continue;
        };
        for coedge in ring.coedges() {
            let ends = edges[coedges[coedge]]
                .ends
                .as_ref()
                .expect("cube edges end");
            for vertex in [&ends.start, &ends.end] {
                if (vertex_z[vertex] - z).abs() < 1e-9 {
                    at.insert(record.face.clone());
                } else {
                    off.insert(record.face.clone());
                }
            }
        }
    }
    at.difference(&off).cloned().collect()
}

fn end_face(producer: i64, end: i64) -> NameEntry {
    NameEntry {
        name: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("sldprt"),
            value: NativeNameValue::Integers(vec![40, producer, 1, 0, end, 100_000]),
        }),
    }
}

#[test]
fn the_caps_of_an_extrusion_in_its_state_pick_the_regions_they_bound() {
    let mut ir = cube();
    // The cube's 10 mm square and a strip beside it that the extrusion
    // leaves out.
    let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    curves.extend([
        line([10.0, 0.0], [14.0, 0.0]),
        line([14.0, 0.0], [14.0, 10.0]),
        line([14.0, 10.0], [10.0, 10.0]),
    ]);
    push_sketch(&mut ir, "Profile", frame(UnitVector3::Z_AXIS), curves);
    push_extrusion(&mut ir, "Boss", "Profile", Boolean::NewBody, 10.0);
    let mut names = BTreeMap::new();
    for (z, end) in [(0.0, 0), (10.0, 1)] {
        let faces = faces_at(&ir, z);
        let [face] = faces.as_slice() else {
            panic!("one face at {z}");
        };
        names.insert(EntityRef::Face(face.clone()), end_face(7, end));
    }
    let state = HeldState {
        records: ir.geometry.clone(),
        names,
    };
    let caps = Caps {
        sketches: &ir.design.sketches,
        entities: &ir.design.sketch_entities,
        producers: HashMap::from([(feature_id("Boss"), 7)]),
        generators: &HashMap::new(),
    };
    let boss = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == feature_id("Boss"))
        .unwrap();

    let picks = caps
        .regions(boss, &state)
        .unwrap()
        .expect("the caps bound one region");
    let Picks::Named(picks) = &picks.picks else {
        panic!("named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("one region: {picks:?}");
    };
    let PickTarget::SketchRegion { region, .. } = &pick.target else {
        panic!("a region pick: {:?}", pick.target);
    };
    assert_eq!(region.outer.len(), 4);
    assert!(region.holes.is_empty());

    // Caps of another producer pick nothing.
    let other = Caps {
        producers: HashMap::from([(feature_id("Boss"), 8)]),
        ..caps
    };
    assert!(other.regions(boss, &state).unwrap().is_none());
}

fn side_face(producer: i64, local: i64) -> NameEntry {
    NameEntry {
        name: None,
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("sldprt"),
            value: NativeNameValue::Integers(vec![74, producer, 1, 0, local]),
        }),
    }
}

#[test]
fn the_side_faces_of_an_extrusion_in_its_state_pick_the_regions_their_curves_bound() {
    let mut ir = cube();
    // The cube's 10 mm square and a strip beside it that shares the square's
    // side at x = 10; the extrusion has no caps in its state.
    let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    curves.extend([
        line([10.0, 0.0], [14.0, 0.0]),
        line([14.0, 0.0], [14.0, 10.0]),
        line([14.0, 10.0], [10.0, 10.0]),
    ]);
    push_sketch(&mut ir, "Profile", frame(UnitVector3::Z_AXIS), curves);
    push_extrusion(&mut ir, "Boss", "Profile", Boolean::NewBody, 10.0);
    let lines = ir
        .design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect::<Vec<_>>();
    let caps_faces = [faces_at(&ir, 0.0), faces_at(&ir, 10.0)].concat();
    let sides = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .filter(|face| !caps_faces.contains(face))
        .collect::<Vec<_>>();
    assert_eq!(sides.len(), 4);
    let names = sides
        .iter()
        .zip(1..)
        .map(|(face, local)| (EntityRef::Face(face.clone()), side_face(7, local)))
        .collect::<BTreeMap<_, _>>();
    let state = HeldState {
        records: ir.geometry.clone(),
        names,
    };
    let square = (1..=4_u32)
        .zip(lines.iter().take(4).cloned())
        .map(|(local, entity)| ((7, local), entity))
        .collect::<HashMap<_, _>>();
    let caps = Caps {
        sketches: &ir.design.sketches,
        entities: &ir.design.sketch_entities,
        producers: HashMap::from([(feature_id("Boss"), 7)]),
        generators: &square,
    };
    let boss = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == feature_id("Boss"))
        .unwrap();

    let picks = caps
        .regions(boss, &state)
        .unwrap()
        .expect("the side curves bound one region");
    let Picks::Named(picks) = &picks.picks else {
        panic!("named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("one region: {picks:?}");
    };
    let PickTarget::SketchRegion { region, .. } = &pick.target else {
        panic!("a region pick: {:?}", pick.target);
    };
    assert_eq!(region.outer.len(), 4);

    // Side curves that name no curve of the sketch pick nothing.
    let elsewhere = square
        .keys()
        .map(|&(producer, local)| ((producer, local + 10), lines[0].clone()))
        .collect::<HashMap<_, _>>();
    let unnamed = Caps {
        generators: &elsewhere,
        ..caps
    };
    assert!(unnamed.regions(boss, &state).unwrap().is_none());
}

#[test]
fn a_separate_region_without_side_faces_does_not_show_the_extrusion_left_it_out() {
    let mut ir = cube();
    // The cube's square and a separate square that cut or added no material.
    let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    curves.extend(polygon(&[
        [20.0, 0.0],
        [24.0, 0.0],
        [24.0, 4.0],
        [20.0, 4.0],
    ]));
    push_sketch(&mut ir, "Profile", frame(UnitVector3::Z_AXIS), curves);
    push_extrusion(&mut ir, "Boss", "Profile", Boolean::NewBody, 10.0);
    let lines = ir
        .design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect::<Vec<_>>();
    let caps_faces = [faces_at(&ir, 0.0), faces_at(&ir, 10.0)].concat();
    let names = ir
        .geometry
        .faces
        .iter()
        .filter(|face| !caps_faces.contains(&face.id))
        .zip(1..)
        .map(|(face, local)| (EntityRef::Face(face.id.clone()), side_face(7, local)))
        .collect::<BTreeMap<_, _>>();
    let state = HeldState {
        records: ir.geometry.clone(),
        names,
    };
    let square = (1..=4_u32)
        .zip(lines.iter().take(4).cloned())
        .map(|(local, entity)| ((7, local), entity))
        .collect::<HashMap<_, _>>();
    let caps = Caps {
        sketches: &ir.design.sketches,
        entities: &ir.design.sketch_entities,
        producers: HashMap::from([(feature_id("Boss"), 7)]),
        generators: &square,
    };
    let boss = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == feature_id("Boss"))
        .unwrap();
    assert!(caps.regions(boss, &state).unwrap().is_none());
}

#[test]
fn a_side_face_whose_curve_is_not_joined_leaves_the_side_curves_incomplete() {
    let mut ir = cube();
    // The cube's square around a concentric circle: the profile is the
    // annulus between them.
    let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    curves.push(circle([5.0, 5.0], 2.0));
    push_sketch(&mut ir, "Profile", frame(UnitVector3::Z_AXIS), curves);
    push_extrusion(&mut ir, "Boss", "Profile", Boolean::NewBody, 10.0);
    let lines = ir
        .design
        .sketch_entities
        .iter()
        .map(|entity| entity.id.clone())
        .collect::<Vec<_>>();
    let caps_faces = [faces_at(&ir, 0.0), faces_at(&ir, 10.0)].concat();
    let sides = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .filter(|face| !caps_faces.contains(face))
        .collect::<Vec<_>>();
    assert_eq!(sides.len(), 4);
    // The square's four side faces, and the circle's side face, local 5,
    // whose curve no identity record joins.
    let mut names = sides
        .iter()
        .zip(1..)
        .map(|(face, local)| (EntityRef::Face(face.clone()), side_face(7, local)))
        .collect::<BTreeMap<_, _>>();
    names.insert(EntityRef::Face(caps_faces[0].clone()), side_face(7, 5));
    let state = HeldState {
        records: ir.geometry.clone(),
        names,
    };
    let square = (1..=4_u32)
        .zip(lines.iter().take(4).cloned())
        .map(|(local, entity)| ((7, local), entity))
        .collect::<HashMap<_, _>>();
    let caps = Caps {
        sketches: &ir.design.sketches,
        entities: &ir.design.sketch_entities,
        producers: HashMap::from([(feature_id("Boss"), 7)]),
        generators: &square,
    };
    let boss = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id == feature_id("Boss"))
        .unwrap();
    assert!(caps.regions(boss, &state).unwrap().is_none());
}
