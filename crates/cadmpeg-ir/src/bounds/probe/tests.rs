// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::SerAdapter;
use serde::Serialize;
use serde_json::Value;

use super::{probe, Floats};
use crate::bounds::{Measure, Measured, MAX_DOCUMENT_DEPTH, MAX_EXPRESSION_DEPTH};
use crate::design::dimension::ParameterRef;
use crate::design::expr::{Neutral, Node, UnaryOp};
use crate::hash::finite_json::admission::CanonicalAdmission;
use crate::hash::finite_json::{
    write_canonical_json_erased, write_serde_json_erased, CanonicalJsonError,
};

fn nest(depth: usize) -> Value {
    (0..depth).fold(Value::Null, |inner, _| Value::Array(vec![inner]))
}

fn negations(depth: usize) -> Neutral<ParameterRef> {
    Neutral(
        (1..depth).fold(Node::Boolean(true), |operand, _| Node::Unary {
            op: UnaryOp::Not,
            operand: Box::new(operand),
        }),
    )
}

type Walked = (Result<(), String>, Measured);

fn described(walked: (Result<(), CanonicalJsonError>, Measured)) -> Walked {
    (walked.0.map_err(|error| error.to_string()), walked.1)
}

/// The walk of the canonical writer through `Measure`, and the probe's walk,
/// of `value` under `admission`.
fn walks(
    admission: CanonicalAdmission<'_, '_>,
    floats: Floats,
    value: &impl Serialize,
) -> (Walked, Walked) {
    let write = |serializer: SerAdapter<'_>| value.serialize(serializer);
    let mut measure = Measure::new(std::io::sink());
    let written = match floats {
        Floats::Refused => write_canonical_json_erased(admission, &mut measure, &write),
        Floats::Null => write_serde_json_erased(admission, &mut measure, &write),
    };
    let measured = described((written, measure.finish()));
    let probed = described(probe(admission, floats, &write));
    (measured, probed)
}

fn assert_same(admission: CanonicalAdmission<'_, '_>, floats: Floats, value: &impl Serialize) {
    let (measured, probed) = walks(admission, floats, value);
    assert_eq!(probed.0, measured.0);
    assert_eq!(probed.1.records, measured.1.records);
    assert_eq!(probed.1.outside, measured.1.outside);
}

fn unlimited() -> CanonicalAdmission<'static, 'static> {
    CanonicalAdmission::unlimited()
}

fn deep_document() -> Value {
    json!({
        "ir_version": "11",
        "geometry": {
            "edges": [{"id": "e", "x": nest(MAX_DOCUMENT_DEPTH - 3)}],
            "points": [
                {"id": "a", "x": nest(MAX_DOCUMENT_DEPTH - 4)},
                {"id": "b", "x": nest(MAX_DOCUMENT_DEPTH - 3)},
                {"id": "c\"\\", "x": nest(MAX_DOCUMENT_DEPTH - 3)}
            ]
        },
        "model": {"parameters": [{"id": "p", "x": nest(MAX_DOCUMENT_DEPTH - 4)}]},
        "native": {"test": {
            "deep": [{"id": "n", "x": nest(MAX_DOCUMENT_DEPTH - 5)}, {"id": "m", "x": [{}, nest(MAX_DOCUMENT_DEPTH - 4)]}]
        }},
        "source": {"kept": nest(MAX_DOCUMENT_DEPTH - 2), "past": nest(MAX_DOCUMENT_DEPTH)}
    })
}

#[test]
fn the_probe_finds_the_records_and_values_the_measure_finds() {
    for floats in [Floats::Refused, Floats::Null] {
        assert_same(unlimited(), floats, &deep_document());
        assert_same(
            unlimited(),
            floats,
            &json!({"source": nest(MAX_DOCUMENT_DEPTH)}),
        );
        assert_same(
            unlimited(),
            floats,
            &json!({"a": [], "b": {}, "c": [[], {}], "d": ""}),
        );
    }
}

#[derive(Serialize)]
struct Parameter {
    id: &'static str,
    expression: Neutral<ParameterRef>,
}

#[derive(Serialize)]
enum Variant {
    Tuple(Value, Value),
    Struct { x: Value },
    Newtype(Value),
    Unit,
}

#[test]
fn the_probe_charges_each_record_holding_an_expression_past_its_bound() {
    let document = json!({"design": {"parameters": [
        Parameter { id: "a", expression: negations(MAX_EXPRESSION_DEPTH) },
        Parameter { id: "b", expression: negations(MAX_EXPRESSION_DEPTH + 1) },
    ]}});
    assert_same(unlimited(), Floats::Refused, &document);
    assert_same(
        unlimited(),
        Floats::Refused,
        &[negations(MAX_EXPRESSION_DEPTH + 1)],
    );
}

#[test]
fn the_probe_nests_variants_as_the_writer_writes_them() {
    let deep = MAX_DOCUMENT_DEPTH - 5;
    for floats in [Floats::Refused, Floats::Null] {
        for variant in [
            Variant::Tuple(nest(deep), Value::Null),
            Variant::Struct { x: nest(deep) },
            Variant::Newtype(nest(deep)),
            Variant::Unit,
        ] {
            assert_same(
                unlimited(),
                floats,
                &json!({"geometry": {"points": [{"id": "a", "v": variant}]}}),
            );
        }
    }
}

#[derive(Serialize)]
struct Floating {
    values: Vec<f64>,
}

#[test]
fn the_probe_refuses_the_float_the_canonical_writer_refuses() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let floating = Floating {
            values: vec![1.0, value],
        };
        let (measured, _) = walks(unlimited(), Floats::Refused, &floating);
        assert!(measured.0.is_err());
        for floats in [Floats::Refused, Floats::Null] {
            assert_same(unlimited(), floats, &floating);
        }
    }
}

#[test]
fn the_probe_stops_where_the_limited_walk_stops() {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let admission = CanonicalAdmission::limited(&ctx, "walk document digest");
    let mut document = deep_document();
    document["source"] = nest(4 * MAX_DOCUMENT_DEPTH);
    let (measured, _) = walks(admission, Floats::Refused, &document);
    assert!(measured.0.is_err());
    assert_same(admission, Floats::Refused, &document);
}

#[test]
fn parallel_probe_matches_serial_depth_and_non_finite() {
    #[derive(Serialize)]
    struct Geometry<'a> {
        points: &'a [Value],
    }
    #[derive(Serialize)]
    struct Doc<'a> {
        ir_version: &'static str,
        geometry: Geometry<'a>,
    }
    impl Serialize for ArenaDoc<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeStruct;
            struct Arena<'a>(&'a [Value]);
            impl Serialize for Arena<'_> {
                fn serialize<S: serde::Serializer>(
                    &self,
                    serializer: S,
                ) -> Result<S::Ok, S::Error> {
                    crate::document::records::records_with_standard_for_test(self.0, serializer, 4)
                }
            }
            struct Geom<'a>(&'a [Value]);
            impl Serialize for Geom<'_> {
                fn serialize<S: serde::Serializer>(
                    &self,
                    serializer: S,
                ) -> Result<S::Ok, S::Error> {
                    let mut g = serializer.serialize_struct("Geometry", 1)?;
                    g.serialize_field("points", &Arena(self.0))?;
                    g.end()
                }
            }
            let mut root = serializer.serialize_struct("Doc", 2)?;
            root.serialize_field("ir_version", "11")?;
            root.serialize_field("geometry", &Geom(self.0))?;
            root.end()
        }
    }
    struct ArenaDoc<'a>(&'a [Value]);
    #[derive(Serialize)]
    struct FloatRow {
        id: String,
        val: f64,
        x: Value,
    }
    struct FloatArenaDoc<'a>(&'a [FloatRow]);
    impl Serialize for FloatArenaDoc<'_> {
        fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use serde::ser::SerializeStruct;
            struct Arena<'a>(&'a [FloatRow]);
            impl Serialize for Arena<'_> {
                fn serialize<S: serde::Serializer>(
                    &self,
                    serializer: S,
                ) -> Result<S::Ok, S::Error> {
                    crate::document::records::records_with_standard_for_test(self.0, serializer, 4)
                }
            }
            struct Geom<'a>(&'a [FloatRow]);
            impl Serialize for Geom<'_> {
                fn serialize<S: serde::Serializer>(
                    &self,
                    serializer: S,
                ) -> Result<S::Ok, S::Error> {
                    let mut g = serializer.serialize_struct("Geometry", 1)?;
                    g.serialize_field("points", &Arena(self.0))?;
                    g.end()
                }
            }
            let mut root = serializer.serialize_struct("Doc", 2)?;
            root.serialize_field("ir_version", "11")?;
            root.serialize_field("geometry", &Geom(self.0))?;
            root.end()
        }
    }

    let mut rows: Vec<Value> = (0..600)
        .map(|i| {
            let depth = if i == 11 || i == 450 {
                MAX_DOCUMENT_DEPTH - 3
            } else {
                i % 5
            };
            json!({"id": format!("p{i}"), "x": nest(depth)})
        })
        .collect();
    let doc = ArenaDoc(&rows);
    let write = |s: SerAdapter<'_>| doc.serialize(s);
    let serial = described(super::probe_with_workers(
        unlimited(),
        Floats::Refused,
        1,
        &write,
    ));
    let parallel = described(super::probe_with_workers(
        unlimited(),
        Floats::Refused,
        4,
        &write,
    ));
    assert_eq!(parallel.0, serial.0);
    assert_eq!(parallel.1.records, serial.1.records);
    assert_eq!(parallel.1.outside, serial.1.outside);

    // Also match Measure on the plain Doc.
    let plain = Doc {
        ir_version: "11",
        geometry: Geometry { points: &rows },
    };
    let (measured, _) = walks(unlimited(), Floats::Refused, &plain);
    assert_eq!(parallel.1.records, measured.1.records);

    // Refusal via recursion depth cap matches serial.
    for max_depth in [8_u64, 16, 64] {
        let arena_s = DecodeArena::new();
        let mut pol = DecodePolicy::service();
        pol.limits.max_recursion_depth = max_depth;
        let ctx_s = DecodeContext::new(&arena_s, &pol, cadmpeg_core::decode::DecodeDepth::Design);
        let serial_lim = described(super::probe_with_workers(
            CanonicalAdmission::limited(&ctx_s, "probe"),
            Floats::Refused,
            1,
            &write,
        ));
        let arena_p = DecodeArena::new();
        let ctx_p = DecodeContext::new(&arena_p, &pol, cadmpeg_core::decode::DecodeDepth::Design);
        let par_lim = described(super::probe_with_workers(
            CanonicalAdmission::limited(&ctx_p, "probe"),
            Floats::Refused,
            4,
            &write,
        ));
        assert_eq!(par_lim.0, serial_lim.0, "max_depth={max_depth}");
        assert_eq!(par_lim.1.records, serial_lim.1.records);
    }

    // Non-finite float inside an arena element matches serial first error and partial bounds.
    let float_rows: Vec<FloatRow> = (0..600)
        .map(|i| FloatRow {
            id: format!("f{i}"),
            val: if i == 333 { f64::NAN } else { 1.0 },
            x: if i == 11 || i == 450 {
                nest(MAX_DOCUMENT_DEPTH - 3)
            } else {
                Value::Null
            },
        })
        .collect();
    let float_doc = FloatArenaDoc(&float_rows);
    let write_float = |s: SerAdapter<'_>| float_doc.serialize(s);
    let serial_nf = described(super::probe_with_workers(
        unlimited(),
        Floats::Refused,
        1,
        &write_float,
    ));
    let par_nf = described(super::probe_with_workers(
        unlimited(),
        Floats::Refused,
        4,
        &write_float,
    ));
    assert!(serial_nf.0.is_err());
    assert_eq!(par_nf.0, serial_nf.0);
    assert_eq!(par_nf.1.records, serial_nf.1.records);
    rows.clear();
}
