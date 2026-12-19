// SPDX-License-Identifier: Apache-2.0
use super::review::edit;

pub(crate) fn malformed_scope() -> Vec<u8> {
    edit(&super::fixture("plate-fillet"), |path, value| {
        if path.ends_with("features.json") {
            value["features"][1]["parameters"]
                .as_array_mut()
                .unwrap()
                .push(cadmpeg_core::json!({"parameterId":"booleanScope","queries":"body"}));
        }
    })
}
