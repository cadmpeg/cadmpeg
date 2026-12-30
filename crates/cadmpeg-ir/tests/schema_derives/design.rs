// SPDX-License-Identifier: Apache-2.0
//! Schema checks for design types.

use cadmpeg_core::serde_erase::json;
use schemars::schema_for;

use cadmpeg_ir::design::scope::DesignScope;

#[test]
fn unproduced_schema_is_a_required_unique_array_of_body_ids() {
    let schema = json::to_value(schema_for!(DesignScope)).unwrap();
    let property = &schema["properties"]["unproduced"];
    assert_eq!(property["type"], "array");
    assert_eq!(property["uniqueItems"], true);
    assert!(property["items"]["$ref"]
        .as_str()
        .unwrap()
        .ends_with("/BodyId"));
    assert!(schema["required"]
        .as_array()
        .unwrap()
        .contains(&cadmpeg_core::json!("unproduced")));
    assert_eq!(schema["additionalProperties"], false);
}
