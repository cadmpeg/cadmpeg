// SPDX-License-Identifier: Apache-2.0
use super::frame;
use cadmpeg_core::json;

#[test]
fn deterministic_face_precedes_top_feature_id() {
    let stored = json!({"origin":{"x":0.0,"y":0.0,"z":0.01},
        "normal":{"x":0.0,"y":0.0,"z":1.0},"x":{"x":0.0,"y":1.0,"z":0.0}});
    let feature = json!({"plane":stored,"parameters":[{"parameterId":"sketchPlane",
        "queries":[{"featureId":"Top","deterministicIds":["support-face"]}]}]});
    let support = json!({"origin":{"x":0.0,"y":0.0,"z":10.0},
        "normal":{"x":0.0,"y":0.0,"z":1.0}});
    let result = frame(
        &feature,
        &|native| {
            assert_eq!(native, "support-face");
            Ok(support.clone())
        },
        &|_| Err("unresolved datum".into()),
    )
    .unwrap();
    assert_eq!(
        result,
        json!({"origin":{"x":0.0,"y":0.0,"z":10.0},
        "normal":{"x":0.0,"y":0.0,"z":1.0},"u_axis":{"x":0.0,"y":1.0,"z":0.0}})
    );
}

fn dummy_feature(query: &str) -> serde_json::Value {
    json!({"parameters":[{"parameterId":"sketchPlane","queries":[{
        "queryString":query,"deterministicIds":["plane-face"]}]}]})
}

#[test]
fn dummy_plane_query_resolves_default_planes_without_a_face() {
    for (name, normal, x) in [
        (
            "Front",
            json!({"x":0.0,"y":-1.0,"z":0.0}),
            json!({"x":1.0,"y":0.0,"z":0.0}),
        ),
        (
            "Top",
            json!({"x":0.0,"y":0.0,"z":1.0}),
            json!({"x":1.0,"y":0.0,"z":0.0}),
        ),
        (
            "Right",
            json!({"x":1.0,"y":0.0,"z":0.0}),
            json!({"x":0.0,"y":1.0,"z":0.0}),
        ),
    ] {
        for query in [
            format!("query=dummyQuery(id+\"{name}.planeOp\",EntityType.FACE);"),
            format!("dummyQuery(id+\"{name}.planeOp\",EntityType.FACE);"),
            format!("query=qCreatedBy(makeId(\"{name}\"),EntityType.FACE);"),
            format!("qCreatedBy(makeId(\"{name}\"), EntityType.FACE);"),
        ] {
            let result = frame(
                &dummy_feature(&query),
                &|_| Err("absent face".into()),
                &|_| Err("unresolved datum".into()),
            )
            .unwrap();
            assert_eq!(result["normal"], normal, "{query}");
            assert_eq!(result["u_axis"], x, "{query}");
        }
    }
}

#[test]
fn dummy_plane_query_resolves_a_created_plane_through_its_feature() {
    let datum = json!({"origin":{"x":0.0,"y":0.0,"z":5.0},
        "normal":{"x":0.0,"y":0.0,"z":1.0},"u_axis":{"x":1.0,"y":0.0,"z":0.0}});
    let result = frame(
        &dummy_feature("query=dummyQuery(id+\"FPlane1.planeOp\",EntityType.FACE);"),
        &|_| Err("absent face".into()),
        &|native| {
            assert_eq!(native, "FPlane1");
            Ok(datum.clone())
        },
    )
    .unwrap();
    assert_eq!(result, datum);
}

#[test]
fn dummy_plane_query_of_another_form_is_not_a_plane() {
    for query in [
        "query=dummyQuery(id+\"Front.planeOp\",EntityType.EDGE);",
        "query=dummyQuery(id+\"Front.wireOp\",EntityType.FACE);",
        "query=dummyQuery(id+\"\",EntityType.FACE);",
    ] {
        assert!(super::dummy_plane_operation(query).is_none(), "{query}");
    }
}
