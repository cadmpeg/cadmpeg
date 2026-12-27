// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn native_four_reference_payload_is_separate_from_five_reference_geometry() {
    let bytes = [
        0xb2, 3, 0x5e, 5, 5, 9, 15, 7, 11, 0x21, 0xb2, 3, 0x5e, 6, 5, 3, 9, 15, 7, 11, 0x21,
    ];
    let native = crate::native::CatiaNative::decode(&bytes);
    assert_eq!(native.consolidated_edge_nodes.len(), 1);
    let wire = json::to_value(&native).expect("native wire");
    let rows = wire["consolidated_four_reference_edges"]
        .as_array()
        .expect("four-reference arena");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["frame"]["payload"], "090f070b21");
    assert_eq!(rows[0]["operands"].as_array().expect("operands").len(), 4);
    assert_eq!(rows[0]["operands"][0]["value"], 2);
    assert_eq!(rows[0]["operands"][1]["value"], 3);
    assert_eq!(rows[0]["terminal"], 0x21);
    assert!(rows[0].get("curve_ref").is_none());
    assert!(rows[0].get("vertex_refs").is_none());
    assert!(rows[0].get("parameter_selectors").is_none());
}
