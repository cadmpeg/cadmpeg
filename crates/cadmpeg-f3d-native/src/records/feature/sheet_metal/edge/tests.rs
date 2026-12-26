use super::{DesignReferenceEdgeFlange, DesignReferenceFlangeEdge};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

#[test]
fn reference_edge_wire_retains_independent_controls() {
    let wire = json!({
        "bend_position": {"value": 2, "offset": 20},
        "radius_control": {"value": 0.25, "offset": 80},
        "edges": [{"group": {"value": 11, "offset": 100}}]
    });
    let construction: DesignReferenceEdgeFlange =
        json::from_value(wire.clone()).expect("partial source controls");
    assert!(construction.height_owner.is_none());
    assert_eq!(
        construction
            .radius_control
            .as_ref()
            .expect("positive control")
            .value
            .get(),
        0.25
    );
    assert_eq!(
        json::to_value(construction).expect("source controls wire"),
        wire
    );
    for key in [
        "bend_position",
        "edge_count",
        "height_datum",
        "radius_control",
        "angle_owner",
        "height_owner",
        "settings",
        "aggregate_group",
        "result_count",
    ] {
        let mut invalid = json!({});
        invalid[key] = serde_json::Value::Null;
        let error = json::from_value::<DesignReferenceEdgeFlange>(invalid)
            .expect_err("null source control")
            .to_string();
        assert!(error.contains(key), "{error}");
    }
    assert!(json::from_value::<DesignReferenceFlangeEdge>(json!({"first_owner":null})).is_err());
}
