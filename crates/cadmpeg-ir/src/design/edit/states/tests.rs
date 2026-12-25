// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value as Json;

use super::strings::string_values;
use super::{ids, reach_in_blocks, reached, select, ExtentIndex};
use crate::document::Topology;
use crate::ids::BodyId;
use crate::schema::ArenaRecord;

/// The string values of the `serde_json::Value` of `value`, sorted.
fn json_strings(value: &impl Serialize) -> Vec<String> {
    let json = crate::hash::finite_json::to_json_value(value).unwrap();
    let mut found = Vec::new();
    let mut stack = vec![&json];
    while let Some(node) = stack.pop() {
        match node {
            Json::String(text) => found.push(text.clone()),
            Json::Array(items) => stack.extend(items),
            Json::Object(object) => stack.extend(object.values()),
            _ => {}
        }
    }
    found.sort();
    found
}

fn collected(value: &impl Serialize) -> Vec<String> {
    let mut found = Vec::new();
    string_values(value, &mut |text| found.push(text.to_owned())).unwrap();
    found.sort();
    found
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum External {
    Unit,
    Newtype(String),
    Tuple(String, u8),
    Struct { name: String },
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Internal {
    Fields { value: String },
    Bare,
}

#[derive(Serialize)]
#[serde(tag = "tag", content = "content")]
enum Adjacent {
    Held(String),
    Empty,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Untagged {
    Text(String),
    Number(f64),
}

#[derive(Serialize)]
struct Wrapped(String);

#[derive(Serialize)]
struct Marker;

#[derive(Serialize)]
struct Inner {
    label: String,
}

#[derive(Serialize)]
struct Shapes {
    text: String,
    letter: char,
    absent: Option<String>,
    present: Option<String>,
    external: Vec<External>,
    internal: Vec<Internal>,
    adjacent: Vec<Adjacent>,
    untagged: Vec<Untagged>,
    wrapped: Wrapped,
    marker: Marker,
    unit: (),
    tuple: (String, f64, bool),
    map: BTreeMap<String, String>,
    numbers: Vec<i64>,
    not_finite: f64,
    #[serde(flatten)]
    inner: Inner,
    #[serde(flatten)]
    extra: BTreeMap<String, String>,
}

#[test]
fn string_values_are_the_strings_of_the_json_value_for_every_serde_shape() {
    let text = |value: &str| value.to_owned();
    let shapes = Shapes {
        text: text("a"),
        letter: 'b',
        absent: None,
        present: Some(text("c")),
        external: vec![
            External::Unit,
            External::Newtype(text("d")),
            External::Tuple(text("e"), 1),
            External::Struct { name: text("f") },
        ],
        internal: vec![Internal::Fields { value: text("g") }, Internal::Bare],
        adjacent: vec![Adjacent::Held(text("h")), Adjacent::Empty],
        untagged: vec![Untagged::Text(text("i")), Untagged::Number(2.0)],
        wrapped: Wrapped(text("j")),
        marker: Marker,
        unit: (),
        tuple: (text("k"), 3.0, true),
        map: BTreeMap::from([(text("key"), text("l"))]),
        numbers: vec![4, 5],
        not_finite: f64::NAN,
        inner: Inner { label: text("m") },
        extra: BTreeMap::from([(text("other"), text("n"))]),
    };
    assert_eq!(collected(&shapes), json_strings(&shapes));
    assert!(collected(&shapes).contains(&text("unit")));
    assert!(!collected(&shapes).contains(&text("key")));
}

fn examples() -> Vec<Topology> {
    vec![
        crate::examples::unit_cube().unwrap().geometry,
        crate::examples::directed_subd_sum().unwrap().geometry,
    ]
}

#[test]
fn string_values_of_each_record_are_the_strings_of_its_json_value() {
    let mut records = 0;
    for topology in examples() {
        macro_rules! compare {
            ($($field:ident $arm:ident),*) => {
                $(for record in &topology.$field {
                    assert_eq!(collected(record), json_strings(record), "{}", record.record_identity());
                    records += 1;
                })*
            };
        }
        topology_arenas!(compare);
    }
    assert!(records > 0);
}

/// The id that the copy in [`two_cubes`] gives to the record `id`.
fn copied(id: &str) -> String {
    format!("{id}-copy")
}

/// The unit cube beside a copy of it, and the ids of the cube.
fn two_cubes() -> (Topology, BTreeSet<String>) {
    let mut topology = crate::examples::unit_cube().unwrap().geometry;
    let own = ids(&topology);
    let mut text = serde_json::to_string(&topology).unwrap();
    for id in &own {
        let quoted = serde_json::to_string(id).unwrap();
        let renamed = serde_json::to_string(&copied(id)).unwrap();
        text = text.replace(&quoted, &renamed);
    }
    let copy: Topology = serde_json::from_str(&text).unwrap();
    macro_rules! append {
        ($($field:ident $arm:ident),*) => {
            $(topology.$field.extend(copy.$field);)*
        };
    }
    topology_arenas!(append);
    (topology, own)
}

#[test]
fn a_body_reaches_what_its_records_name_but_not_the_parents_of_a_named_record() {
    let (mut topology, own) = two_cubes();
    let body = |id: String| BodyId::try_from(id).unwrap();
    let cube = topology.bodies[0].id.clone();
    let copy = body(copied(cube.as_str()));
    let named = topology.coedges[0].clone();
    let partner = copied(named.id.as_str());
    topology
        .coedges
        .iter_mut()
        .find(|coedge| coedge.id.as_str() == partner)
        .unwrap()
        .radial_next = named.id.clone();

    assert_eq!(reached(&topology, &[]).unwrap(), BTreeSet::new());
    assert_eq!(
        reached(&topology, &[body(format!("{cube}-absent"))]).unwrap(),
        BTreeSet::new()
    );
    assert_eq!(
        reached(&topology, std::slice::from_ref(&cube)).unwrap(),
        own
    );

    // The copy reaches the cube's coedge it names, and through it that
    // coedge's partner and edge with the edge's vertices, points and curve.
    // It does not reach the coedge's loop: a record does not reach its parent.
    let edge = topology
        .edges
        .iter()
        .find(|edge| edge.id == named.edge)
        .unwrap();
    let ends = edge.ends.as_ref().unwrap();
    let mut expected: BTreeSet<String> = own.iter().map(|id| copied(id)).collect();
    expected.extend(
        [
            named.id.as_str(),
            named.radial_next.as_str(),
            edge.id.as_str(),
            edge.carrier.curve().unwrap().as_str(),
        ]
        .map(str::to_owned),
    );
    for vertex in [&ends.start, &ends.end] {
        let vertex = topology
            .vertices
            .iter()
            .find(|item| &item.id == vertex)
            .unwrap();
        expected.extend([
            vertex.id.as_str().to_owned(),
            vertex.point.as_str().to_owned(),
        ]);
    }
    assert!(!expected.contains(named.owner_loop.as_str()));
    assert_eq!(
        reached(&topology, std::slice::from_ref(&copy)).unwrap(),
        expected
    );
    assert_eq!(reached(&topology, &[cube, copy]).unwrap(), ids(&topology));
}

/// The ids `bodies` reach where a record names each string value of its
/// JSON rendering that is another record's id, other than a reference to
/// its parent.
fn string_reach(topology: &Topology, bodies: &[BodyId]) -> BTreeSet<String> {
    use cadmpeg_core::serde_erase::ErasedSerialize;
    use std::collections::{HashMap, HashSet};

    let mut records: HashMap<&str, &dyn ErasedSerialize> = HashMap::new();
    macro_rules! index {
        ($($field:ident $arm:ident),*) => {
            $(for record in &topology.$field {
                records.insert(record.record_identity(), record);
            })*
        };
    }
    topology_arenas!(index);
    let mut children: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut parents: HashSet<(&str, &str)> = HashSet::new();
    macro_rules! adopt {
        ($arena:ident, $parent:ident) => {
            for record in &topology.$arena {
                children
                    .entry(record.$parent.as_str())
                    .or_default()
                    .push(record.id.as_str());
                parents.insert((record.id.as_str(), record.$parent.as_str()));
            }
        };
    }
    adopt!(regions, body);
    adopt!(shells, region);
    adopt!(faces, shell);
    adopt!(loops, face);
    adopt!(coedges, owner_loop);
    let mut held = BTreeSet::new();
    let mut stack: Vec<&str> = bodies
        .iter()
        .filter_map(|body| records.get_key_value(body.as_str()).map(|(id, _)| *id))
        .collect();
    while let Some(id) = stack.pop() {
        if !held.insert(id.to_owned()) {
            continue;
        }
        if let Some(items) = children.get(id) {
            stack.extend(items);
        }
        string_values(records[id], &mut |text| {
            if text != id {
                if let Some((&named, _)) = records.get_key_value(text) {
                    if !parents.contains(&(id, named)) {
                        stack.push(named);
                    }
                }
            }
        })
        .unwrap();
    }
    held
}

/// `topology` with every id that `rename` maps rewritten, through the JSON
/// rendering.
fn renamed(topology: &Topology, rename: impl Fn(&str) -> Option<String>) -> Topology {
    let mut text = serde_json::to_string(topology).unwrap();
    for id in ids(topology) {
        if let Some(to) = rename(&id) {
            let quoted = serde_json::to_string(&id).unwrap();
            text = text.replace(&quoted, &serde_json::to_string(&to).unwrap());
        }
    }
    serde_json::from_str(&text).unwrap()
}

#[test]
fn the_typed_reach_is_the_reach_through_string_values() {
    let (mut crossed, _) = two_cubes();
    let named = crossed.coedges[0].clone();
    let partner = copied(named.id.as_str());
    crossed
        .coedges
        .iter_mut()
        .find(|coedge| coedge.id.as_str() == partner)
        .unwrap()
        .radial_next = named.id.clone();
    // A coedge of the cube shares its id with a face of the copy and its
    // loop with the copy's shell: the last record of an id names for it,
    // and each record of an id keeps its parent pointer out of the walk.
    let (shared, _) = two_cubes();
    let face = copied(shared.faces[0].id.as_str());
    let shell = copied(shared.shells[0].id.as_str());
    let coedge = shared.coedges[0].id.as_str().to_owned();
    let owner_loop = shared.coedges[0].owner_loop.as_str().to_owned();
    let shared = renamed(&shared, |id| {
        (id == face)
            .then(|| coedge.clone())
            .or_else(|| (id == shell).then(|| owner_loop.clone()))
    });
    let mut topologies = examples();
    topologies.extend([crossed, shared]);
    let mut compared = 0;
    for topology in &topologies {
        // One index serves every body list of the topology.
        let index = ExtentIndex::new(topology).unwrap();
        let bodies: Vec<BodyId> = topology.bodies.iter().map(|body| body.id.clone()).collect();
        let mut sets: Vec<Vec<BodyId>> = bodies.iter().map(|body| vec![body.clone()]).collect();
        sets.extend([Vec::new(), bodies.clone()]);
        for set in sets {
            let expected = string_reach(topology, &set);
            assert_eq!(reached(topology, &set).unwrap(), expected, "{set:?}");
            let records = if set.is_empty() {
                Topology::default()
            } else {
                select(topology, &expected)
            };
            assert_eq!(index.records(&set).unwrap(), records, "{set:?}");
            assert_eq!(topology.clone().into_extent(&set).unwrap(), records);
            for block in [1, 2, 3] {
                let reach = reach_in_blocks(topology, &set, block).unwrap();
                let held: BTreeSet<String> =
                    reach.held_ids().into_iter().map(str::to_owned).collect();
                assert_eq!(held, expected, "{set:?} in blocks of {block}");
            }
            compared += 1;
        }
    }
    assert!(compared >= 8);
}

#[test]
fn reach_and_extent_parts_match_reference_with_orphans_and_partial_subsets() {
    use crate::design::evaluation::{CurrentState, EvaluationStatus};
    use crate::design::ids::ContainerId;
    use crate::design::refs::Position;
    use crate::design::scope::DesignScope;
    use crate::ids::{CurveId, PointId, ProductDefinitionId, SurfaceId};

    let mut ir = crate::examples::unit_cube().unwrap();
    let cube_only = ir.geometry.clone();
    let all_bodies: Vec<BodyId> = cube_only.bodies.iter().map(|b| b.id.clone()).collect();
    let def = ProductDefinitionId::mint("test:edit:product-definition#root").unwrap();
    let cid = ContainerId::mint("test:edit:container#1").unwrap();
    ir.design.scopes.push(DesignScope {
        definition: def.clone(),
        roots: vec![cid.clone()],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });

    // Without orphans, full bodies reach 100% of topology (Borrowed cow).
    let current_all = CurrentState {
        at: Position::Start(cid.clone()),
        bodies: all_bodies.clone(),
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    };
    let full_reach = reach_in_blocks(&ir.geometry, &all_bodies, 2).unwrap();
    assert!(full_reach.whole);
    let (records, _) = ir.extent_parts(&def, &current_all).unwrap();
    assert!(matches!(records, std::borrow::Cow::Borrowed(_)));

    // Add orphan entities (unreferenced point/curve/surface); reach must exclude them.
    let mut with_orphans = two_cubes().0;
    let orphan_pt = PointId::mint("test:model:point#orphan").unwrap();
    let orphan_cv = CurveId::mint("test:model:curve#orphan").unwrap();
    let orphan_sf = SurfaceId::mint("test:model:surface#orphan").unwrap();
    let mut pt = with_orphans.points[0].clone();
    pt.id = orphan_pt.clone();
    with_orphans.points.push(pt);
    let mut cv = with_orphans.curves[0].clone();
    cv.id = orphan_cv.clone();
    with_orphans.curves.push(cv);
    let mut sf = with_orphans.surfaces[0].clone();
    sf.id = orphan_sf.clone();
    with_orphans.surfaces.push(sf);

    let orphan_bodies: Vec<BodyId> = with_orphans.bodies.iter().map(|b| b.id.clone()).collect();
    let orphan_reach = reach_in_blocks(&with_orphans, &orphan_bodies, 2).unwrap();
    assert!(!orphan_reach.whole);
    assert_eq!(
        reached(&with_orphans, &orphan_bodies).unwrap(),
        string_reach(&with_orphans, &orphan_bodies)
    );
    assert!(!orphan_reach.contains(orphan_pt.as_str()));
    assert!(!orphan_reach.contains(orphan_cv.as_str()));
    assert!(!orphan_reach.contains(orphan_sf.as_str()));

    ir.geometry = with_orphans;
    let partial = CurrentState {
        at: Position::Start(cid),
        bodies: vec![orphan_bodies[0].clone()],
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    };
    let (subset_records, _) = ir.extent_parts(&def, &partial).unwrap();
    assert!(matches!(subset_records, std::borrow::Cow::Owned(_)));
    let expected_ids = string_reach(&ir.geometry, &partial.bodies);
    assert_eq!(ids(&subset_records), expected_ids);
    assert_eq!(
        subset_records
            .faces
            .iter()
            .map(|f| f.id.as_str())
            .collect::<Vec<_>>(),
        ir.geometry
            .faces
            .iter()
            .filter(|f| expected_ids.contains(f.id.as_str()))
            .map(|f| f.id.as_str())
            .collect::<Vec<_>>()
    );

    // Empty body list on a non-empty topology must yield an empty selection without panicking.
    let empty_current = CurrentState {
        at: partial.at.clone(),
        bodies: Vec::new(),
        poses: BTreeMap::new(),
        status: EvaluationStatus::Current,
        native_ref: None,
    };
    let (empty_records, _) = ir.extent_parts(&def, &empty_current).unwrap();
    assert!(ids(&empty_records).is_empty());
}

#[test]
fn demand_driven_reach_matches_full_string_reach_for_small_body_subset() {
    let base = crate::examples::unit_cube().unwrap().geometry;
    let base_body = base.bodies[0].id.as_str().to_owned();
    let mut combined = base.clone();
    // Append 5 extra copies so selecting 1 body out of 6 satisfies `1 * 4 < 6`
    // and exercises the demand-driven BFS path.
    for copy_idx in 1..=5_usize {
        let tag = format!("-c{copy_idx}");
        let clone = renamed(&base, |id| Some(format!("{id}{tag}")));
        combined.bodies.extend(clone.bodies);
        combined.regions.extend(clone.regions);
        combined.shells.extend(clone.shells);
        combined.faces.extend(clone.faces);
        combined.loops.extend(clone.loops);
        combined.coedges.extend(clone.coedges);
        combined.edges.extend(clone.edges);
        combined.vertices.extend(clone.vertices);
        combined.points.extend(clone.points);
        combined.surfaces.extend(clone.surfaces);
        combined.curves.extend(clone.curves);
        combined.subds.extend(clone.subds);
        combined.pcurves.extend(clone.pcurves);
        combined
            .procedural_surfaces
            .extend(clone.procedural_surfaces);
        combined.procedural_curves.extend(clone.procedural_curves);
    }
    assert_eq!(combined.bodies.len(), 6);
    let selected = vec![BodyId::mint(base_body).unwrap()];
    let expected = string_reach(&combined, &selected);
    let reach = reach_in_blocks(&combined, &selected, 2).unwrap();
    let actual: BTreeSet<String> = reach.held_ids().into_iter().map(str::to_owned).collect();
    assert!(!reach.whole);
    assert_eq!(actual, expected);

    // Also test a subset that does NOT take demand-driven BFS (`2 * 4 >= 6`).
    let two = vec![combined.bodies[0].id.clone(), combined.bodies[2].id.clone()];
    let expected_two = string_reach(&combined, &two);
    let reach_two = reach_in_blocks(&combined, &two, 2).unwrap();
    let actual_two: BTreeSet<String> = reach_two
        .held_ids()
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(actual_two, expected_two);
}
