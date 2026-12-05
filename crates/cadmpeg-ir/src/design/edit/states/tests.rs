// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value as Json;

use super::strings::string_values;
use super::{ids, reached};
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

/// The records the bodies reach, each record's names read from its
/// `serde_json::Value`.
fn reached_through_json(topology: &Topology, bodies: &[BodyId]) -> BTreeSet<String> {
    let known = ids(topology);
    let mut names: BTreeMap<String, Vec<String>> = BTreeMap::new();
    macro_rules! mentions {
        ($($field:ident $arm:ident),*) => {
            $(for record in &topology.$field {
                let own = record.record_identity();
                let found = json_strings(record)
                    .into_iter()
                    .filter(|text| text != own && known.contains(text))
                    .collect();
                names.insert(own.to_owned(), found);
            })*
        };
    }
    topology_arenas!(mentions);
    let mut parents: BTreeSet<(String, String)> = BTreeSet::new();
    let mut children: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut adopt = |child: &str, parent: &str| {
        parents.insert((child.to_owned(), parent.to_owned()));
        children
            .entry(parent.to_owned())
            .or_default()
            .push(child.to_owned());
    };
    for record in &topology.regions {
        adopt(record.id.as_str(), record.body.as_str());
    }
    for record in &topology.shells {
        adopt(record.id.as_str(), record.region.as_str());
    }
    for record in &topology.faces {
        adopt(record.id.as_str(), record.shell.as_str());
    }
    for record in &topology.loops {
        adopt(record.id.as_str(), record.face.as_str());
    }
    for record in &topology.coedges {
        adopt(record.id.as_str(), record.owner_loop.as_str());
    }
    let mut held = BTreeSet::new();
    let mut stack: Vec<String> = bodies
        .iter()
        .map(|body| body.as_str().to_owned())
        .filter(|body| known.contains(body))
        .collect();
    while let Some(id) = stack.pop() {
        if !held.insert(id.clone()) {
            continue;
        }
        stack.extend(children.get(&id).into_iter().flatten().cloned());
        for named in names.get(&id).into_iter().flatten() {
            if !parents.contains(&(id.clone(), named.clone())) {
                stack.push(named.clone());
            }
        }
    }
    held
}

#[test]
fn reached_is_the_closure_over_the_names_of_the_json_value() {
    for topology in examples() {
        let every: Vec<BodyId> = topology.bodies.iter().map(|body| body.id.clone()).collect();
        let mut starts = vec![Vec::new(), every.clone()];
        starts.extend(every.iter().map(|body| vec![body.clone()]));
        for bodies in starts {
            let expected = reached_through_json(&topology, &bodies);
            assert_eq!(reached(&topology, &bodies).unwrap(), expected);
        }
    }
    assert!(examples()
        .iter()
        .any(|topology| !topology.bodies.is_empty()));
}
