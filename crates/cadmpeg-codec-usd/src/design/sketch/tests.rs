// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::json;
use serde_json::Value;

use super::{pack, same, unpack, Identities, Names, Packed, PARAMETERS};
use crate::design::record::Data;

/// The entities `e:N` and the parameters `p:N`, whose value is `N`.
struct Ids(Vec<String>);

impl Names for Ids {
    fn entity(&self, id: &str) -> Option<i64> {
        id.strip_prefix("e:")?.parse().ok()
    }

    fn parameter(&self, id: &str) -> Option<(f64, String)> {
        let value = id.strip_prefix("p:")?;
        Some((value.parse().ok()?, format!("/P{value}")))
    }
}

impl Identities for Ids {
    fn entity(&self, place: usize) -> String {
        format!("e:{place}")
    }

    fn parameter(&self, place: usize) -> Option<String> {
        Some(format!("p:{}", self.0.get(place)?.strip_prefix("/P")?))
    }
}

fn entity(kind: &str, curve: &Value) -> Value {
    json!({
        "definition": { "kind": "free", "value": { "kind": kind, "value": curve } },
        "roles": [],
        "native_options": {},
        "source_settings": {},
    })
}

fn constraint(kind: &str, value: &Value) -> Value {
    json!({
        "relation": { "kind": kind, "value": value },
        "native_options": {},
        "source_settings": {},
    })
}

fn sketch(entities: &[Value], constraints: &[Value]) -> Value {
    json!({
        "loops": [],
        "entities": entities,
        "constraints": constraints,
        "native_options": {},
        "source_settings": {},
    })
}

fn packed(record: &Value) -> (Value, Packed) {
    let mut rest = record.clone();
    let packed = pack(&mut rest, 10.0, &Ids(Vec::new()));
    (rest, packed)
}

fn array<'p>(packed: &'p Packed, name: &str) -> Option<&'p Data> {
    packed
        .properties
        .iter()
        .find(|(_, held, _)| held.strip_prefix("cadmpeg:sketch:") == Some(name))
        .map(|(_, _, data)| data)
}

fn restored(rest: Value, packed: Packed) -> Result<Value, String> {
    let held: BTreeMap<String, Data> = packed
        .properties
        .into_iter()
        .map(|(_, name, data)| (name, data))
        .collect();
    let mut record = rest;
    unpack(&mut record, &held, 10.0, &Ids(packed.parameters)).map(|_| record)
}

fn assert_inverse(record: &Value) {
    let (rest, packed) = packed(record);
    let back = restored(rest, packed).expect("the arrays hold a sketch");
    assert!(same(&back, record), "{back}\n{record}");
}

#[test]
fn each_curve_has_its_arrays_in_layer_units_and_degrees() {
    let quarter = std::f64::consts::FRAC_PI_2;
    let center = json!({ "u": 10.0, "v": 20.0 });
    for (kind, curve, points, scalars) in [
        ("point", center.clone(), vec![1.0, 2.0, 0.0], vec![]),
        (
            "line",
            json!({ "start": center, "end": { "u": 0.0, "v": 5.0 } }),
            vec![1.0, 2.0, 0.0, 0.0, 0.5, 0.0],
            vec![],
        ),
        (
            "infinite_line",
            json!({ "through": center, "direction": [0.0, 1.0] }),
            vec![1.0, 2.0, 0.0],
            vec![0.0, 1.0],
        ),
        (
            "circle",
            json!({ "center": center, "radius": 5.0 }),
            vec![1.0, 2.0, 0.0],
            vec![0.5],
        ),
        (
            "arc",
            json!({ "center": center, "radius": 5.0, "start": 0.0, "end": quarter }),
            vec![1.0, 2.0, 0.0],
            vec![0.5, 0.0, 90.0],
        ),
        (
            "ellipse",
            json!({ "center": center, "major": [1.0, 0.0], "radii": [5.0, 2.0] }),
            vec![1.0, 2.0, 0.0],
            vec![1.0, 0.0, 0.5, 0.2],
        ),
        (
            "nurbs",
            json!({
                "degree": 1,
                "knots": [0.0, 0.0, 1.0, 1.0],
                "periodic": false,
                "poles": {
                    "kind": "rational",
                    "points": [
                        { "point": center, "weight": 1.0 },
                        { "point": { "u": 0.0, "v": 5.0 }, "weight": 2.0 },
                    ],
                },
            }),
            vec![1.0, 2.0, 0.0, 0.0, 0.5, 0.0],
            vec![2.0, 0.0, 0.0, 1.0, 1.0, 1.0, 2.0],
        ),
    ] {
        let record = sketch(&[entity(kind, &curve)], &[]);
        let (rest, packed) = packed(&record);
        assert_eq!(rest.get("entities"), None, "{kind} stays in the record");
        assert_eq!(
            array(&packed, "entityPoints"),
            Some(&Data::Vectors(3, points)),
            "{kind}"
        );
        let held = array(&packed, "entityScalars");
        assert_eq!(
            held,
            (!scalars.is_empty())
                .then_some(Data::Reals(scalars))
                .as_ref(),
            "{kind}"
        );
        assert_inverse(&record);
    }
}

#[test]
fn a_curve_that_the_arrays_cannot_hold_stays_in_the_record() {
    let periodic = json!({
        "degree": 1,
        "knots": [0.0, 0.5, 1.0],
        "periodic": true,
        "poles": {
            "kind": "polynomial",
            "points": [{ "u": 0.0, "v": 0.0 }, { "u": 1.0, "v": 0.0 }],
        },
    });
    let record = sketch(
        &[
            entity("point", &json!({ "u": 0.0, "v": 0.0 })),
            entity("nurbs", &periodic),
        ],
        &[],
    );
    let (rest, packed) = packed(&record);
    assert_eq!(rest["entities"]["places"], json!([1]));
    assert_eq!(
        array(&packed, "entityPointCounts"),
        Some(&Data::Integers(vec![1, 0]))
    );
    assert_inverse(&record);
}

#[test]
fn uses_roles_and_loops_are_arrays() {
    let mut center = entity("point", &json!({ "u": 0.0, "v": 0.0 }));
    center["roles"] = json!([
        { "of": "e:1", "role": { "kind": "center" } },
        { "of": "e:1", "role": { "kind": "focus", "value": 1 } },
    ]);
    center["construction"] = json!(true);
    let mut circle = entity(
        "circle",
        &json!({ "center": { "u": 0.0, "v": 0.0 }, "radius": 5.0 }),
    );
    circle["construction"] = json!(false);
    circle["centerline"] = json!(true);
    let mut record = sketch(&[center, circle], &[]);
    record["loops"] = json!([
        { "kind": "boundary", "value": [{ "entity": "e:1", "reversed": true }] },
    ]);
    let (rest, packed) = packed(&record);
    assert_eq!(rest, json!({}));
    let tokens =
        |tokens: &[&str]| Data::Texts(tokens.iter().map(|token| (*token).to_owned()).collect());
    for (name, data) in [
        ("entityUses", tokens(&["construction", "model"])),
        ("centerlineEntities", Data::Integers(vec![1])),
        ("roleEntities", Data::Integers(vec![0, 0])),
        ("roleOwners", Data::Integers(vec![1, 1])),
        ("roleTypes", tokens(&["center", "focus"])),
        ("roleIndices", Data::Integers(vec![-1, 1])),
        ("loopCounts", Data::Integers(vec![1])),
        ("loopEntities", Data::Integers(vec![1])),
        ("loopReversed", Data::Bools(vec![true])),
    ] {
        assert_eq!(array(&packed, name), Some(&data), "{name}");
    }
    assert_inverse(&record);
}

#[test]
fn constraints_name_their_entities_and_parameters() {
    let line = entity(
        "line",
        &json!({ "start": { "u": 0.0, "v": 0.0 }, "end": { "u": 1.0, "v": 0.0 } }),
    );
    let of = |place: usize| json!({ "kind": "entity", "value": format!("e:{place}") });
    let origin = json!({ "kind": "frame", "value": "origin" });
    let record = sketch(
        &[line.clone(), line],
        &[
            constraint("coincident", &json!({ "a": of(0), "b": origin })),
            constraint("horizontal", &json!({ "a": of(0) })),
            constraint(
                "length",
                &json!({ "of": ["e:0"], "value": { "kind": "parameter", "value": "p:4" } }),
            ),
            constraint(
                "distance",
                &json!({
                    "a": of(0),
                    "b": of(1),
                    "along": { "kind": "vertical" },
                    "value": { "kind": "negated", "value": "p:4" },
                }),
            ),
            constraint(
                "radial",
                &json!({
                    "of": "e:1",
                    "measure": "diameter",
                    "value": { "kind": "literal", "value": 30.0 },
                }),
            ),
        ],
    );
    let (rest, packed) = packed(&record);
    assert_eq!(rest, json!({}));
    assert_eq!(packed.parameters, ["/P4"]);
    assert_eq!(
        array(&packed, "operandEntities"),
        Some(&Data::Integers(vec![0, -1, 0, 0, 0, 1, 1]))
    );
    assert_eq!(
        array(&packed, "constraintParameters"),
        Some(&Data::Integers(vec![-1, -1, 0, 0, -1]))
    );
    assert_eq!(
        array(&packed, "negatedConstraints"),
        Some(&Data::Integers(vec![3]))
    );
    let Some(Data::Texts(types)) = array(&packed, "constraintTypes") else {
        panic!("the sketch has no constraint types");
    };
    assert_eq!(
        types,
        &[
            "coincident",
            "horizontal",
            "length",
            "verticalDistance",
            "diameter"
        ]
    );
    let Some(Data::Reals(values)) = array(&packed, "constraintValues") else {
        panic!("the sketch has no constraint values");
    };
    assert!(values[0].is_nan() && values[1].is_nan());
    assert_eq!(values[2..], [4.0, -4.0, 3.0]);
    assert_inverse(&record);
}

#[test]
fn arrays_that_do_not_agree_are_refused_by_name() {
    let line = entity(
        "line",
        &json!({ "start": { "u": 0.0, "v": 0.0 }, "end": { "u": 1.0, "v": 0.0 } }),
    );
    let length = constraint(
        "length",
        &json!({ "of": ["e:0"], "value": { "kind": "parameter", "value": "p:4" } }),
    );
    let record = sketch(&[line], &[length]);
    for (name, data, reason) in [
        ("entityTypes", Data::Texts(Vec::new()), "entityTypes"),
        (
            "entityPoints",
            Data::Vectors(3, vec![0.0; 3]),
            "entityPoints",
        ),
        (
            "constraintTypes",
            Data::Texts(Vec::new()),
            "constraintTypes",
        ),
        ("operandEntities", Data::Integers(vec![9]), "identity 9"),
        ("constraintParameters", Data::Integers(vec![1]), PARAMETERS),
    ] {
        let (rest, mut packed) = packed(&record);
        for (_, held, value) in &mut packed.properties {
            if held.strip_prefix("cadmpeg:sketch:") == Some(name) {
                *value = data.clone();
            }
        }
        let refused = restored(rest, packed).expect_err(name);
        assert!(refused.contains(reason), "{refused}");
    }
}
