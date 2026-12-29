// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use serde_json::Value;

use super::{decode, encode, Data, Element, Link, Property, Sources, Targets, MAX_DEPTH};

/// Links the texts `prim:N` and `prim:N#kind:M`, and drives the parameter
/// `driver`.
struct Paths;

fn link(text: &str) -> Option<Link> {
    let (prim, element) = match text.strip_prefix("prim:")?.split_once('#') {
        Some((prim, element)) => (prim, Some(element)),
        None => (text.strip_prefix("prim:")?, None),
    };
    let element = match element.map(|element| element.split_once(':')) {
        None => None,
        Some(None) => Some(Element {
            kind: text.split_once('#')?.1.to_owned(),
            index: None,
        }),
        Some(Some((kind, index))) => Some(Element {
            kind: kind.to_owned(),
            index: Some(index.parse().ok()?),
        }),
    };
    Some(Link {
        prim: prim.parse().ok()?,
        element,
    })
}

impl Targets for Paths {
    fn link(&mut self, text: &str) -> Option<Link> {
        link(text)
    }

    fn driver(&mut self, id: &str) -> Option<(f64, String)> {
        (id == "driver").then(|| (2.5, "/P.value".to_owned()))
    }
}

impl Sources for Paths {
    fn identity(&mut self, link: &Link) -> Result<String, String> {
        Ok(match &link.element {
            None => format!("prim:{}", link.prim),
            Some(Element { kind, index: None }) => format!("prim:{}#{kind}", link.prim),
            Some(Element {
                kind,
                index: Some(index),
            }) => format!("prim:{}#{kind}:{index}", link.prim),
        })
    }

    fn parameter(&mut self, path: &str) -> Result<String, String> {
        match path {
            "/P.value" => Ok("driver".to_owned()),
            _ => Err(format!("{path} names no parameter")),
        }
    }
}

fn encoded(record: &Value) -> Vec<Property> {
    let mut out = Vec::new();
    for (name, value) in record.as_object().into_iter().flatten() {
        encode(value, name, &mut Paths, &mut out);
    }
    out
}

fn property(name: &str, data: Data) -> Property {
    Property {
        name: name.to_owned(),
        data,
    }
}

#[test]
fn each_form_of_a_record_has_an_inverse() {
    for value in [
        json!(null),
        json!(true),
        json!(-3),
        json!(u64::MAX),
        json!(1.0),
        json!("text"),
        json!({}),
        json!([]),
        json!([true, false]),
        json!([1, 2]),
        json!([1.5, 2.0]),
        json!(["a", "b"]),
        json!([1, 2.5, "a", null, [], {}]),
        json!([[1.0, 2.0], [3.0]]),
        json!({ "x": 1.0, "y": 2.0, "z": 3.0 }),
        json!({ "x": 1, "y": 2, "z": 3 }),
        json!([{ "u": 1.0, "v": 2.0 }, { "u": 3.0, "v": 4.0 }]),
        json!([{ "u": 1.0, "v": 2.0 }, { "x": 3.0, "y": 4.0 }]),
        json!({ "snake_case": 1, "b2": { "kind": "literal", "value": 4.0 } }),
        json!({ "not a field": 1, "Upper": 2, "trailing_": 3 }),
        json!({ "prim:0": 1, "prim:2#face:4": 2, "prim:3#definition": 3 }),
        json!({ "prim:0": 1, "other key": 2 }),
        json!("prim:7"),
        json!("prim:7#edge:12"),
        json!(["prim:1", "prim:2#body"]),
        json!(["prim:1", "text"]),
        json!({ "kind": "parameter", "value": "driver" }),
        json!({ "kind": "parameter", "value": "prim:4" }),
    ] {
        let record = json!({ "field": value });
        let properties = encoded(&record);
        assert_eq!(decode(properties, &mut Paths), Ok(record));
    }
    assert_eq!(decode(Vec::new(), &mut Paths), Ok(json!({})));
}

#[test]
fn a_reference_and_a_driven_number_are_no_text() {
    assert_eq!(
        encoded(&json!({ "edge": "prim:7#edge:12" })),
        [
            property("edge:_ref", Data::Integer(7)),
            property("edge:_element", Data::Text("edge".to_owned())),
            property("edge:_index", Data::Integer(12)),
        ]
    );
    assert_eq!(
        encoded(&json!({ "radius": { "kind": "parameter", "value": "driver" } })),
        [property("radius", Data::Driven(2.5, "/P.value".to_owned()))]
    );
}

#[test]
fn a_malformed_record_is_refused_by_name() {
    let deep = vec!["a"; MAX_DEPTH + 1].join(":");
    for (properties, name) in [
        (
            vec![
                property("a:_count", Data::Integer(2)),
                property("a:_0", Data::Integer(1)),
            ],
            "a:_count",
        ),
        (
            vec![
                property("a", Data::Integer(2)),
                property("a:b", Data::Integer(1)),
            ],
            "a is both",
        ),
        (vec![property("a", Data::Real(f64::NAN))], "a: "),
        (vec![property("a:_ref", Data::Real(1.0))], "a:_ref"),
        (vec![property("a", Data::Vector(vec![1.0, 2.0]))], "a: "),
        (vec![property("a:_xyz", Data::Vector(vec![1.0]))], "tuple"),
        (
            vec![property("a:_keys", Data::Texts(vec!["k".to_owned()]))],
            "a has no element 0",
        ),
        (
            vec![property("a", Data::Driven(1.0, "/Q.value".to_owned()))],
            "/Q.value",
        ),
        (vec![property(&deep, Data::Integer(1))], &deep),
    ] {
        let reason = decode(properties, &mut Paths).expect_err(name);
        assert!(reason.contains(name), "{reason}");
    }
}
