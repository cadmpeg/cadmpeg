// SPDX-License-Identifier: Apache-2.0
use super as query;
use crate::test_support::projection::{changed, selected};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;
use std::fmt::Write as _;

#[test]
fn compressed_reference_expansion_has_a_budget_and_a_depth_limit() {
    // The literal itself stays small while its backward references would make
    // the neutral JSON exponentially large without accounting for each clone.
    let mut literal = "%A29S1$x".to_owned();
    for i in 0..40 {
        write!(literal, "A2R{i:x}R{i:x}").unwrap();
    }
    let mut query = json!({});
    query["queryString"] = json!(format!(
        "query=qCompressed(1.0,{},id);",
        json::to_string(&literal).unwrap()
    ));
    assert!(query::resolved(&query)
        .unwrap_err()
        .reason
        .contains("reference limit"));
    let mut literal = "%A47S1$x".to_owned();
    for i in 0..70 {
        // Each completed array wraps the preceding cached value, keeping the
        // encoded nesting shallow while the referenced tree grows deeper.
        write!(literal, "A1R{i:x}").unwrap();
    }
    query["queryString"] = json!(format!(
        "query=qCompressed(1.0,{},id);",
        json::to_string(&literal).unwrap()
    ));
    assert!(query::resolved(&query)
        .unwrap_err()
        .reason
        .contains("nesting limit"));
}

#[test]
fn compressed_queries_are_bounded_and_truncation_never_panics() {
    let mut query = Value::Null;
    changed(|response| query = selected(response).clone());
    let original = query["queryString"].as_str().unwrap().to_owned();
    assert!(query::resolved(&query).is_ok());
    for n in 0..original.trim_end_matches(';').len() {
        query["queryString"] = json!(&original[..n]);
        assert!(query::resolved(&query).is_err());
    }
    for encoded in [
        "%Rffff",
        "%Affff",
        "%M1S1$kR1",
        "%M2S1$kD1R0D2",
        "&100001$eA==",
    ] {
        query["queryString"] = json!(format!(
            "query=qCompressed(1.0,{},id);",
            json::to_string(encoded).unwrap()
        ));
        assert!(query::resolved(&query).is_err(), "{encoded}");
    }
}

#[test]
fn typed_query_unions_preserve_nested_operand_order() {
    let compact = "%B5$QueryM2S9$queryTypeB9$QueryTypeS5$UNIONSa$subqueriesA2M2S9$queryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS1$zM2S9$queryTypeS5$UNIONSa$subqueriesA1M2S9$queryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS1$a";
    let source = json!({"queryString":format!("query=qCompressed(1.0,{},id);",json::to_string(compact).unwrap())});
    let leaves = query::resolved_leaves(&source).unwrap();
    assert_eq!(
        leaves
            .iter()
            .map(|leaf| leaf["sketchEntityId"].clone())
            .collect::<Vec<_>>(),
        vec![json!("z"), json!("a")]
    );
}

#[test]
fn query_unions_require_nonempty_operand_arrays() {
    for compact in [
        "%M2S9$queryTypeS5$UNIONSa$subqueriesA0",
        "%M2S9$queryTypeS5$UNIONSa$subqueriesS1$x",
    ] {
        let source = json!({"queryString":format!("query=qCompressed(1.0,{},id);",json::to_string(compact).unwrap())});
        assert!(query::resolved_leaves(&source).is_err());
    }
}

#[test]
fn recursive_union_checks_outer_and_nested_contradictions() {
    // Outer query record `entityType="FACE"` vs inner UNION leaf `entityType="EDGE"` must contradict.
    let outer_edge = json!({
        "entityType": "FACE",
        "queryString": "query=qCompressed(1.0,\"%M2S9$queryTypeS5$UNIONSa$subqueriesA1M2S9$queryTypeS6$POCKETSa$entityTypeS4$EDGE\",id);"
    });
    // Nested UNION with parent `entityType="FACE"` vs child UNION leaf `entityType="EDGE"` must contradict.
    let nested_edge = json!({
        "queryString": "query=qCompressed(1.0,\"%M3S9$queryTypeS5$UNIONSa$entityTypeS4$FACESa$subqueriesA1M2S9$queryTypeS5$UNIONSa$subqueriesA1M2S9$queryTypeSd$SKETCH_ENTITYSa$entityTypeS4$EDGE\",id);"
    });
    for source in [outer_edge, nested_edge] {
        let err = query::resolved_leaves(&source).unwrap_err();
        assert!(err.reason.contains("contradict"), "{}", err.reason);
    }
}

fn compressed(literal: &str) -> Value {
    json!({"queryString":format!("query=qCompressed(1.0,{},id);",json::to_string(literal).unwrap())})
}

#[test]
fn a_string_of_three_fragments_joins_them_and_caches_the_whole() {
    // The fragments a, b and c take table slots 0 to 2; the joined string takes slot 3.
    let value = query::resolved(&compressed("%A2S1.1.1$abcS-3$")).unwrap();
    assert_eq!(value, json!(["a.b.c", "a.b.c"]));
}

#[test]
fn a_string_with_too_many_fragments_refuses() {
    let sizes = vec!["1"; 17].join(".");
    let reason = query::resolved(&compressed(&format!("%S{sizes}${}", "x".repeat(17))))
        .unwrap_err()
        .reason;
    assert!(reason.contains("more fragments than the limit"), "{reason}");
}

fn plain(source: &str) -> Value {
    json!({ "queryString": source })
}

#[test]
fn a_plain_sketch_entity_query_states_the_same_object_as_its_compressed_form() {
    let value = query::resolved(&plain(
        "query=sketchEntityQuery(id+\"Fa_1.wireOp\",EntityType.VERTEX,\"7f96-01\");",
    ))
    .unwrap();
    assert_eq!(
        value,
        json!({"queryType":"SKETCH_ENTITY","entityType":"VERTEX","historyType":"CREATION",
        "operationId":["Fa_1.wireOp"],"sketchEntityId":"7f96-01"})
    );
    let expanded = query::resolved(&compressed(
        "%M5Sa$entityTypeS6$VERTEXSb$historyTypeS8$CREATIONSb$operationIdA1Sb$Fa_1.wireOpS9$queryTypeSd$SKETCH_ENTITYSe$sketchEntityIdS7$7f96-01",
    ))
    .unwrap();
    assert_eq!(value, expanded);
}

#[test]
fn a_plain_face_query_binds_its_vertices_and_reads_whole_numbers_as_sides() {
    let source = "{var subQ0=sketchEntityQuery(id+\"Fb_1.wireOp\",EntityType.EDGE,\"a.0.5\");\
        var subQ1=sketchEntityQuery(id+\"Fb_1.wireOp\",EntityType.EDGE,\"a.0.4\");\
        var subQ2=makeQuery(id+\"Fb_1.imprint\",\"INTERSECT\",EntityType.VERTEX,{\"derivedFrom\":[subQ1,subQ0]});\
        query=makeQuery(id+\"Fb_1.imprint\",\"IMPRINT\",EntityType.FACE,{\"disambiguationData\":[topologyDisambiguation([[makeQuery(id+\"Fb_1.imprint\",\"IMPRINT\",EntityType.EDGE,{\"disambiguationData\":[topologyDisambiguation([[subQ2,1.0]])],\"derivedFrom\":subQ1}),-1.0]])]});}";
    let value = query::resolved(&plain(source)).unwrap();
    assert_eq!(value["queryType"], "IMPRINT");
    assert_eq!(value["entityType"], "FACE");
    let [edge, side] = value["disambiguationData"][0]["entities"][0]
        .as_array()
        .unwrap()
        .as_slice()
    else {
        panic!("{value}");
    };
    assert_eq!(side.as_i64(), Some(-1));
    assert_eq!(edge["derivedFrom"]["sketchEntityId"], "a.0.4");
    let vertex = &edge["disambiguationData"][0]["entities"][0];
    assert_eq!(vertex[1].as_i64(), Some(1));
    assert_eq!(vertex[0]["queryType"], "INTERSECT");
    assert_eq!(vertex[0]["derivedFrom"][0]["sketchEntityId"], "a.0.4");
    assert_eq!(vertex[0]["derivedFrom"][1]["sketchEntityId"], "a.0.5");
}

#[test]
fn a_plain_query_outside_the_stated_forms_refuses_and_never_panics() {
    let source = "query=makeQuery(id+\"Fb_1.imprint\",\"IMPRINT\",EntityType.FACE,{\"derivedFrom\":sketchEntityQuery(id+\"Fb_1.wireOp\",EntityType.EDGE,\"e\")});";
    assert!(query::resolved(&plain(source)).is_ok());
    for n in 0..source.len() {
        assert!(query::resolved(&plain(&source[..n])).is_err(), "{n}");
    }
    for bad in [
        "query=makeQuery(id+\"o\",\"IMPRINT\",EntityType.FACE,{\"k\":1,\"k\":2});",
        "query=makeQuery(id+\"o\",\"IMPRINT\",EntityType.FACE,{}); query=makeQuery(",
        "query=makeQuery(id+\"o\",\"IMPRINT\",EntityType.FACE,{\"queryType\":\"X\"});",
        "query=makeQuery(unbound,\"IMPRINT\",EntityType.FACE);",
        "query=sketchEntityQuery(id+\"o\",EntityType.EDGE);",
        "query=otherQuery(id+\"o\") + makeQuery(",
        "var subQ0=makeQuery(id+\"o\",\"A\",EntityType.FACE);var subQ0=makeQuery(id+\"o\",\"A\",EntityType.FACE);query=subQ0;makeQuery(",
    ] {
        assert!(query::resolved(&plain(bad)).is_err(), "{bad}");
    }
}

#[test]
fn a_plain_query_that_cannot_be_stated_stays_a_selection_by_its_ids() {
    let node = json!({
        "queryString": "query=makeQuery(id+\"o\",\"A\",EntityType.FACE,3);",
        "deterministicIds": ["JGC"],
    });
    assert_eq!(query::resolved_leaves(&node).unwrap(), vec![node]);
}

#[test]
fn repeated_plain_variables_charge_the_reference_budget() {
    let mut source = String::from("{var a=makeQuery(id+\"o\",\"A\",EntityType.FACE,{\"k\":[");
    source.push_str(&"\"xxxxxxxxxxxxxxxx\",".repeat(200));
    source.push_str("0]});");
    let mut last = "a".to_owned();
    for i in 0..30 {
        let name = format!("b{i}");
        write!(
            source,
            "var {name}=makeQuery(id+\"o\",\"A\",EntityType.FACE,{{\"l\":[{last},{last}]}});"
        )
        .unwrap();
        last = name;
    }
    write!(source, "query={last};}}").unwrap();
    assert!(query::resolved(&plain(&source))
        .unwrap_err()
        .reason
        .contains("limit"));
}

#[test]
fn a_plain_dummy_query_keeps_its_numeric_third_argument() {
    let value = query::resolved(&plain(
        "query=dummyQuery(id+\"Fa_1.opHelix\",EntityType.VERTEX,1.0);",
    ))
    .unwrap();
    assert_eq!(
        value,
        json!({"queryType":"DUMMY","entityType":"VERTEX","historyType":"CREATION",
        "operationId":["Fa_1.opHelix"],"dummyParameter":1})
    );
    assert!(query::resolved(&plain(
        "query=dummyQuery(id+\"Fa_1.opHelix\",EntityType.VERTEX,\"x\");"
    ))
    .is_err());
}

#[test]
fn a_plain_dummy_query_states_a_built_in_operation_face() {
    let value = query::resolved(&plain(
        "query=dummyQuery(id+\"Front.planeOp\",EntityType.FACE);",
    ))
    .unwrap();
    assert_eq!(
        value,
        json!({"queryType":"DUMMY","entityType":"FACE","historyType":"CREATION",
        "operationId":["Front.planeOp"]})
    );
    assert!(query::is_plain_dummy(&plain(
        "query=dummyQuery(id+\"Front.planeOp\",EntityType.FACE);"
    )));
    assert!(!query::is_plain_dummy(&plain(
        "query=sketchEntityQuery(id+\"Fa_1.wireOp\",EntityType.VERTEX,\"p\");"
    )));
}

#[test]
fn a_make_id_sketch_query_preserves_the_named_feature_and_entity() {
    let value = query::resolved(&plain(
        "query=sketchEntityQuery(makeId(\"source-sketch\"),EntityType.EDGE,\"construction-line\");",
    ))
    .unwrap();
    assert_eq!(
        value,
        json!({"queryType":"SKETCH_ENTITY","entityType":"EDGE","historyType":"CREATION",
        "operationId":["source-sketch"],"sketchEntityId":"construction-line"})
    );
    assert!(query::resolved(&plain(
        "query=sketchEntityQuery(makeId(1),EntityType.EDGE,\"construction-line\");"
    ))
    .is_err());
}

#[test]
fn a_boolean_takes_no_slot_of_the_value_table() {
    // Values are numbered as they complete: `a` is 0, the Boolean takes no number, and `b` is 1.
    let value = query::resolved(&compressed("%M3S1$aFS1$bR1S1$cR0")).unwrap();
    assert_eq!(value, json!({"a": false, "b": "b", "c": "a"}));
    let value = query::resolved(&compressed("%M2S1$aTS1$bR1")).unwrap();
    assert_eq!(value, json!({"a": true, "b": "b"}));
}
