// SPDX-License-Identifier: Apache-2.0
//! Member collection schema checks.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;

use cadmpeg_ir::members::NonEmptyMembers;

#[test]
fn nonempty_members_schema_requires_a_member() {
    for (value, valid) in [
        (json!([]), false),
        (json!([7]), true),
        (json!([7, 7]), true),
    ] {
        assert_eq!(
            json::from_value::<NonEmptyMembers<u32>>(value).is_ok(),
            valid
        );
    }
    let schema = json::to_value(schemars::schema_for!(NonEmptyMembers<u32>)).unwrap();
    assert_eq!(schema["type"], "array");
    assert_eq!(schema["minItems"], 1);
}
