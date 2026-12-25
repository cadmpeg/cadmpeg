// SPDX-License-Identifier: Apache-2.0
use crate::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_core::serde_erase::json;
fn group(role: u64, member: u32, scope: u32) -> DesignConstructionOperandGroup {
    json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:group#20", "scope_record_index": scope,
        "scope_reference_ordinal": 2, "record_index": 20,
        "byte_offset": 0, "class_tag": "338", "role": role,
        "members": [member], "member_offsets": [0], "frame": {
            "member_count_offset": 0, "opaque_index": 1,
            "opaque_index_offset": 18, "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22, "variant": false
        }, "role_offset": 0, "paired_class_tag": "261", "paired_byte_offset": 0
    }))
    .unwrap()
}
mod deleted_group;
mod prior_feature;
mod simple_recipe;
