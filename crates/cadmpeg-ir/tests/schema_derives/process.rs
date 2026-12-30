// SPDX-License-Identifier: Apache-2.0
//! Schema checks for process types.

use cadmpeg_core::serde_erase::json;
use schemars::schema_for;

use cadmpeg_ir::process::tool::Uuid;

#[test]
fn a_uuid_schema_states_the_lower_case_pattern() {
    let schema = json::to_value(schema_for!(Uuid)).unwrap();
    assert_eq!(
        schema["pattern"],
        "^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
    );
}
