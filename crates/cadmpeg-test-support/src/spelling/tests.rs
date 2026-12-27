use super::{canonical_text, from_json_value, write_repeating, SpellingSweep, Step};
use cadmpeg_core::serde_erase::json;

#[test]
fn the_repeated_key_is_the_first_key_of_the_named_object_only() {
    let value = cadmpeg_core::json!({"a": [{"b": 1, "c": 2}, {"b": 3}], "d": {"e": 4}});
    let mut text = String::new();
    write_repeating(
        &value,
        &[Step::Key("a".to_owned()), Step::Index(1)],
        "b",
        &mut text,
    );
    assert_eq!(text, r#"{"a":[{"b":1,"c":2},{"b":3,"b":3}],"d":{"e":4}}"#);
    let mut text = String::new();
    write_repeating(&value, &[], "a", &mut text);
    assert_eq!(
        text,
        r#"{"a":[{"b":1,"c":2},{"b":3}],"a":[{"b":1,"c":2},{"b":3}],"d":{"e":4}}"#
    );
}

#[test]
fn every_example_document_has_one_spelling() {
    let documents = [
        cadmpeg_ir::CadIr::empty(),
        cadmpeg_ir::examples::unit_cube().expect("the unit cube builds"),
        cadmpeg_ir::examples::directed_subd_sum().expect("the subd sum builds"),
    ];
    let values = documents
        .iter()
        .map(|ir| json::to_value(ir).expect("a CadIr serializes"))
        .collect::<Vec<_>>();
    let mut sweep = SpellingSweep::default();
    for value in &values {
        sweep.learn(value);
    }
    let mut accepting = std::collections::BTreeSet::new();
    for (ir, value) in documents.iter().zip(&values) {
        accepting.extend(sweep.sweep(value).expect("an example reads back"));
        let text = ir.to_canonical_json().expect("an example writes");
        let read = cadmpeg_ir::CadIr::from_json(&text).expect("an example reads its own text");
        assert_eq!(read.to_canonical_json().expect("rewrites"), text);
    }
    assert!(sweep.probes > 0);
    assert!(
        accepting.is_empty(),
        "{} second spellings are admitted:\n{}",
        accepting.len(),
        accepting.into_iter().collect::<Vec<_>>().join("\n")
    );
}

#[test]
fn an_optional_record_that_states_no_field_is_no_empty_map() {
    let document = |shape: serde_json::Value| {
        let mut document = json::to_value(cadmpeg_ir::CadIr::empty()).expect("a CadIr serializes");
        document["design"]["features"] = cadmpeg_core::json!([{
            "id": "test:history:feature#hole",
            "definition": {"operation": {"kind": "hole", "value": {
                "positions": {"kind": "points", "value": {
                    "points": {"at": {"kind": "input"}, "picks": {"kind": "unread"}},
                }},
                "shape": shape,
                "series": [],
                "native_options": {},
                "source_settings": {},
            }}},
        }]);
        document
    };
    let chamfered = document(cadmpeg_core::json!({"kind": "bore", "near_chamfer": {}}));
    let plain = document(cadmpeg_core::json!({"kind": "bore"}));
    let canonical = |value| {
        canonical_text(&from_json_value::<cadmpeg_ir::CadIr>(value).expect("hole reads"))
            .expect("hole writes")
    };
    assert_ne!(canonical(&chamfered), canonical(&plain));
    let found = SpellingSweep::default()
        .sweep(&chamfered)
        .expect("the hole reads back");
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_delta_map_entry_written_null_is_a_distinct_value() {
    let mut document = json::to_value(cadmpeg_ir::CadIr::empty()).expect("a CadIr serializes");
    let eval = |id: &str, owners: serde_json::Value| {
        cadmpeg_core::json!({
            "content": {
                "base": {"kind": "empty"},
                "delta": {
                    "instance_bodies": [],
                    "members": {},
                    "names": [],
                    "owners": owners,
                    "poses": [],
                    "records": cadmpeg_ir::document::Topology::default(),
                    "removed": [],
                },
            },
            "id": id,
            "of": {"kind": "state", "value": {"kind": "start", "value": "test:sweep:container#0"}},
            "scope": "test:sweep:product-definition#0",
            "status": "current",
        })
    };
    document["design"]["evaluations"] = cadmpeg_core::json!([
        eval(
            "test:sweep:evaluation#0",
            cadmpeg_core::json!({
                "test:sweep:body#0": null,
                "test:sweep:body#1": "test:sweep:product-definition#0",
            }),
        ),
        eval(
            "test:sweep:evaluation#1",
            cadmpeg_core::json!({
                "test:sweep:body#0": "test:sweep:product-definition#0",
                "test:sweep:body#2": null,
            }),
        ),
    ]);
    let mut sweep = SpellingSweep::default();
    sweep.learn(&document);
    let found = sweep.sweep(&document).expect("the evaluations read back");
    assert!(found.is_empty(), "{found:?}");
}
