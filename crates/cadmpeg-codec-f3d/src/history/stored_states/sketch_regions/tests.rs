// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, HashSet};

use cadmpeg_asm::brep::AsmBrep;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{AttributeId, BodyId, CoedgeId, EdgeId, FaceId, LoopId, RegionId, ShellId};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::{Coedge, Face, Loop, Region, Shell};

use super::SketchRegionState;
use crate::brep::graph_ops::sketch_region_bodies;

fn body(n: u64) -> BodyId {
    BodyId::mint(format!("test:brep:body#{n}")).unwrap()
}

fn region(n: u64) -> RegionId {
    RegionId::mint(format!("test:brep:region#{n}")).unwrap()
}

fn shell(n: u64) -> ShellId {
    ShellId::mint(format!("test:brep:shell#{n}")).unwrap()
}

fn face(n: u64) -> FaceId {
    FaceId::mint(format!("test:brep:face#{n}")).unwrap()
}

fn ring(n: u64) -> LoopId {
    LoopId::mint(format!("test:brep:loop#{n}")).unwrap()
}

fn edge(n: u64) -> EdgeId {
    EdgeId::mint(format!("test:brep:edge#{n}")).unwrap()
}

/// How an attribute row is stored.
#[derive(Clone, Copy)]
enum Payload {
    SketchLink,
    Plain,
}

fn attribute(key: u64, target: AttributeTarget, payload: Payload) -> SourceAttribute {
    let values = match payload {
        Payload::SketchLink => [
            AttributeValue::String("sketch_attrib_def".into()),
            AttributeValue::Integer(1),
            AttributeValue::Integer(1),
            AttributeValue::Integer(0),
            AttributeValue::Integer(7),
            AttributeValue::Integer(1),
            AttributeValue::Integer(0),
            AttributeValue::Integer(0),
            AttributeValue::Integer(0),
        ]
        .into_iter()
        .map(Some)
        .collect(),
        Payload::Plain => vec![Some(AttributeValue::Integer(3))],
    };
    SourceAttribute {
        values,
        ..SourceAttribute::new(
            AttributeId::mint(format!("test:brep:attribute#{key}")).unwrap(),
            InstanceTarget::new(target),
            "test".into(),
        )
    }
}

#[derive(Clone, Copy)]
enum Arena {
    Regions,
    Shells,
    Faces,
    Loops,
    Coedges,
    Attributes,
}

/// The rows of a graph by key, beside the state kept from them.
struct Harness {
    face: Face,
    ring: Loop,
    coedge: Coedge,
    regions: BTreeMap<u64, Region>,
    shells: BTreeMap<u64, Shell>,
    faces: BTreeMap<u64, Face>,
    loops: BTreeMap<u64, Loop>,
    coedges: BTreeMap<u64, Coedge>,
    attributes: BTreeMap<u64, SourceAttribute>,
    state: SketchRegionState<u64>,
}

impl Harness {
    fn new() -> Self {
        let cube = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
        Self {
            face: cube.faces[0].clone(),
            ring: cube.loops[0].clone(),
            coedge: cube.coedges[0].clone(),
            regions: BTreeMap::new(),
            shells: BTreeMap::new(),
            faces: BTreeMap::new(),
            loops: BTreeMap::new(),
            coedges: BTreeMap::new(),
            attributes: BTreeMap::new(),
            state: SketchRegionState::new(),
        }
    }

    fn region(&mut self, key: u64, id: u64, owner: u64) {
        let row = Region::new(region(id), body(owner), Vec::new());
        self.state.upsert_region(key, &row).unwrap();
        self.regions.insert(key, row);
    }

    fn shell(&mut self, key: u64, id: u64, owner: u64, wire: bool) {
        let row = if wire {
            Shell::with_wire_edge(shell(id), region(owner), edge(999))
        } else {
            Shell::new(shell(id), region(owner))
        };
        self.state.upsert_shell(key, &row).unwrap();
        self.shells.insert(key, row);
    }

    fn face(&mut self, key: u64, id: u64, owner: u64) {
        let mut row = self.face.clone();
        row.id = face(id);
        row.shell = shell(owner);
        self.state.upsert_face(key, &row).unwrap();
        self.faces.insert(key, row);
    }

    fn ring(&mut self, key: u64, id: u64, owner: u64) {
        let mut row = self.ring.clone();
        row.id = ring(id);
        row.face = face(owner);
        self.state.upsert_loop(key, &row).unwrap();
        self.loops.insert(key, row);
    }

    fn coedge(&mut self, key: u64, owner: u64, on: u64) {
        let mut row = self.coedge.clone();
        row.id = CoedgeId::mint(format!("test:brep:coedge#{key}")).unwrap();
        row.owner_loop = ring(owner);
        row.edge = edge(on);
        self.state.upsert_coedge(key, &row).unwrap();
        self.coedges.insert(key, row);
    }

    fn attribute(&mut self, key: u64, target: AttributeTarget, payload: Payload) {
        let row = attribute(key, target, payload);
        self.state.upsert_attribute(key, &row).unwrap();
        self.attributes.insert(key, row);
    }

    fn link(&mut self, key: u64, on: u64) {
        self.attribute(key, AttributeTarget::Edge(edge(on)), Payload::SketchLink);
    }

    fn remove(&mut self, arena: Arena, key: u64) {
        match arena {
            Arena::Regions => {
                self.state.remove_region(key).unwrap();
                self.regions.remove(&key);
            }
            Arena::Shells => {
                self.state.remove_shell(key).unwrap();
                self.shells.remove(&key);
            }
            Arena::Faces => {
                self.state.remove_face(key).unwrap();
                self.faces.remove(&key);
            }
            Arena::Loops => {
                self.state.remove_loop(key).unwrap();
                self.loops.remove(&key);
            }
            Arena::Coedges => {
                self.state.remove_coedge(key).unwrap();
                self.coedges.remove(&key);
            }
            Arena::Attributes => {
                self.state.remove_attribute(key).unwrap();
                self.attributes.remove(&key);
            }
        }
    }

    fn asm(&self) -> AsmBrep {
        AsmBrep {
            regions: self.regions.values().cloned().collect(),
            shells: self.shells.values().cloned().collect(),
            faces: self.faces.values().cloned().collect(),
            loops: self.loops.values().cloned().collect(),
            coedges: self.coedges.values().cloned().collect(),
            attributes: self.attributes.values().cloned().collect(),
            ..AsmBrep::default()
        }
    }

    /// Asserts the kept bodies are those the whole-graph pass finds, and
    /// returns them.
    fn check(&self) -> HashSet<BodyId> {
        let asm = self.asm();
        let expected = sketch_region_bodies(&asm);
        let kept: HashSet<BodyId> = self.state.bodies().cloned().collect();
        assert_eq!(kept, expected);
        for owner in &expected {
            assert!(self.state.is_sketch_region_body(owner));
        }
        let rebuilt = SketchRegionState::from_asm(&asm).unwrap();
        assert_eq!(rebuilt.bodies().cloned().collect::<HashSet<_>>(), expected);
        expected
    }

    fn classifies(&self, owner: u64) -> bool {
        let owner = body(owner);
        let expected = self.check();
        assert_eq!(
            self.state.is_sketch_region_body(&owner),
            expected.contains(&owner)
        );
        expected.contains(&owner)
    }

    /// A sketch region `n` of body `owner`: one shell, face and loop whose two
    /// coedges sit on edges `10n` and `10n + 1`, each with a sketch link.
    fn sketch_region(&mut self, n: u64, owner: u64) {
        self.shell(n, n, n, false);
        self.face(n, n, n);
        self.ring(n, n, n);
        for offset in 0..2 {
            let key = n * 10 + offset;
            self.coedge(key, n, key);
            self.link(key, key);
        }
        self.region(n, n, owner);
    }

    fn assert_vacant(&self) {
        let edges = &self.state.graph;
        let loops = &edges.loops;
        let faces = &loops.faces;
        let shells = &faces.shells;
        let regions = &shells.regions;
        assert!(edges.nodes.is_empty());
        assert!(loops.nodes.is_empty());
        assert!(faces.nodes.is_empty());
        assert!(shells.nodes.is_empty());
        assert!(regions.nodes.is_empty());
        assert!(regions.bodies.tallies.is_empty());
        assert!(regions.bodies.classified.is_empty());
    }
}

/// A deterministic linear congruential generator.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: u64) -> u64 {
        let next = u128::from(self.0)
            .checked_mul(6_364_136_223_846_793_005)
            .and_then(|value| value.checked_add(1_442_695_040_888_963_407))
            .unwrap()
            % (1_u128 << 64);
        self.0 = u64::try_from(next).unwrap();
        (self.0 >> 33) % bound
    }
}

fn random_step(harness: &mut Harness, rng: &mut Lcg) {
    match rng.below(100) {
        0..=9 => {
            let (key, id, owner) = (rng.below(8), rng.below(6), rng.below(4));
            harness.region(key, id, owner);
        }
        10..=13 => harness.remove(Arena::Regions, rng.below(8)),
        14..=23 => {
            let (key, id, owner) = (rng.below(10), rng.below(7), rng.below(6));
            let wire = rng.below(10) == 0;
            harness.shell(key, id, owner, wire);
        }
        24..=26 => harness.remove(Arena::Shells, rng.below(10)),
        27..=36 => {
            let (key, id, owner) = (rng.below(10), rng.below(8), rng.below(7));
            harness.face(key, id, owner);
        }
        37..=39 => harness.remove(Arena::Faces, rng.below(10)),
        40..=49 => {
            let (key, id, owner) = (rng.below(12), rng.below(9), rng.below(8));
            harness.ring(key, id, owner);
        }
        50..=52 => harness.remove(Arena::Loops, rng.below(12)),
        53..=67 => {
            let (key, owner, on) = (rng.below(24), rng.below(9), rng.below(7));
            harness.coedge(key, owner, on);
        }
        68..=72 => harness.remove(Arena::Coedges, rng.below(24)),
        73..=87 => {
            let key = rng.below(14);
            let (target, payload) = match rng.below(10) {
                0..=5 => (
                    AttributeTarget::Edge(edge(rng.below(7))),
                    Payload::SketchLink,
                ),
                6 => (AttributeTarget::Edge(edge(rng.below(7))), Payload::Plain),
                7 => (AttributeTarget::Face(face(rng.below(8))), Payload::Plain),
                8 => (
                    AttributeTarget::Face(face(rng.below(8))),
                    Payload::SketchLink,
                ),
                _ => (
                    AttributeTarget::Body(body(rng.below(4))),
                    Payload::SketchLink,
                ),
            };
            harness.attribute(key, target, payload);
        }
        _ => harness.remove(Arena::Attributes, rng.below(14)),
    }
}

#[test]
fn the_fixture_attribute_stores_a_sketch_curve_link() {
    let link = attribute(0, AttributeTarget::Edge(edge(0)), Payload::SketchLink);
    assert!(crate::brep::stores_sketch_curve_link(&link));
    let plain = attribute(1, AttributeTarget::Edge(edge(0)), Payload::Plain);
    assert!(!crate::brep::stores_sketch_curve_link(&plain));
}

#[test]
fn random_changes_keep_the_bodies_of_the_whole_graph_pass() {
    let mut classified_steps = 0_u32;
    let mut transitions = 0_u32;
    for seed in 0..12_u64 {
        let mut rng = Lcg(seed
            .checked_mul(0x9e37_79b9)
            .unwrap()
            .checked_add(17)
            .unwrap());
        let mut harness = Harness::new();
        let mut previous = HashSet::new();
        for _ in 0..400 {
            random_step(&mut harness, &mut rng);
            let bodies = harness.check();
            if !bodies.is_empty() {
                classified_steps = classified_steps.checked_add(1).unwrap();
            }
            if bodies != previous {
                transitions = transitions.checked_add(1).unwrap();
            }
            previous = bodies;
        }
        for key in 0..24 {
            for arena in [
                Arena::Regions,
                Arena::Shells,
                Arena::Faces,
                Arena::Loops,
                Arena::Coedges,
                Arena::Attributes,
            ] {
                harness.remove(arena, key);
                harness.check();
            }
        }
        harness.assert_vacant();
    }
    assert!(
        classified_steps > 200,
        "{classified_steps} classified steps"
    );
    assert!(transitions > 50, "{transitions} transitions");
}

#[test]
fn a_body_without_regions_is_never_classified() {
    let mut harness = Harness::new();
    assert!(!harness.classifies(0));
    harness.sketch_region(0, 0);
    harness.remove(Arena::Regions, 0);
    // Every row below the region holds, but no region row names the body.
    assert!(!harness.classifies(0));
    harness.region(0, 0, 0);
    assert!(harness.classifies(0));
    harness.region(1, 0, 0);
    assert!(harness.classifies(0));
    harness.remove(Arena::Regions, 0);
    assert!(harness.classifies(0));
    harness.remove(Arena::Regions, 1);
    assert!(!harness.classifies(0));
    assert!(harness.state.bodies_graph().tallies.is_empty());
}

#[test]
fn an_empty_or_loopless_region_keeps_its_body_unclassified() {
    let mut harness = Harness::new();
    harness.sketch_region(0, 0);
    assert!(harness.classifies(0));
    harness.region(1, 1, 0);
    assert!(!harness.classifies(0));
    harness.shell(1, 1, 1, false);
    harness.face(1, 1, 1);
    // The face has no loop, so the region reaches no edge.
    assert!(!harness.classifies(0));
    harness.ring(1, 1, 1);
    assert!(!harness.classifies(0));
    harness.coedge(10, 1, 10);
    assert!(!harness.classifies(0));
    harness.link(10, 10);
    assert!(harness.classifies(0));
    harness.remove(Arena::Loops, 1);
    assert!(!harness.classifies(0));
}

#[test]
fn a_face_attribute_unclassifies_a_sketch_body() {
    let mut harness = Harness::new();
    harness.sketch_region(0, 0);
    assert!(harness.classifies(0));
    harness.attribute(50, AttributeTarget::Face(face(0)), Payload::Plain);
    assert!(!harness.classifies(0));
    harness.attribute(51, AttributeTarget::Face(face(0)), Payload::SketchLink);
    assert!(!harness.classifies(0));
    harness.remove(Arena::Attributes, 50);
    assert!(!harness.classifies(0));
    harness.remove(Arena::Attributes, 51);
    assert!(harness.classifies(0));
    // Retargeting a link from its edge to the face takes both away.
    harness.attribute(0, AttributeTarget::Face(face(0)), Payload::SketchLink);
    assert!(!harness.classifies(0));
    harness.link(0, 0);
    assert!(harness.classifies(0));
}

#[test]
fn a_rerouted_coedge_flips_region_eligibility() {
    let mut harness = Harness::new();
    harness.sketch_region(0, 0);
    harness.sketch_region(1, 1);
    assert!(harness.classifies(0));
    assert!(harness.classifies(1));
    // Onto an edge without a link, and back.
    harness.coedge(0, 0, 5);
    assert!(!harness.classifies(0));
    harness.coedge(0, 0, 0);
    assert!(harness.classifies(0));
    // An unlinked coedge in region 1 fails it; moving it to region 0's
    // loop moves the failure there.
    harness.coedge(30, 1, 6);
    assert!(harness.classifies(0));
    assert!(!harness.classifies(1));
    harness.coedge(30, 0, 6);
    assert!(!harness.classifies(0));
    assert!(harness.classifies(1));
    // The link arriving on the edge passes both.
    harness.link(30, 6);
    assert!(harness.classifies(0));
    assert!(harness.classifies(1));
    // A loop moving off region 1's face leaves it no edge.
    harness.ring(1, 1, 7);
    assert!(!harness.classifies(1));
}

#[test]
fn a_wire_edge_shell_fails_its_region() {
    let mut harness = Harness::new();
    harness.sketch_region(0, 0);
    assert!(harness.classifies(0));
    harness.shell(9, 9, 0, true);
    assert!(!harness.classifies(0));
    harness.shell(9, 9, 0, false);
    assert!(harness.classifies(0));
    harness.shell(9, 9, 0, true);
    harness.remove(Arena::Shells, 9);
    assert!(harness.classifies(0));
}
