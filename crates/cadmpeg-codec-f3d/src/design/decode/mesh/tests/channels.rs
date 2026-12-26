// SPDX-License-Identifier: Apache-2.0
use cadmpeg_test_support::wire;

use crate::design::decode::mesh::mesh_attribute_channels;

#[test]
fn indexed_mesh_channels_project_default_and_override_selectors() {
    let attribute = crate::paramesh::MeshAttribute {
        role: 4,
        resource_guid: None,
        authored_name: None,
        groups: crate::paramesh::UniqueFaceGroups::default(),
        elements: crate::paramesh::MeshElements::Float {
            width: crate::paramesh::FloatWidth::Quad,
            values: (0..80).collect(),
        },
        addressing: crate::paramesh::MeshAttributeAddressing::Corner(vec![0, 2]),
    };
    let mut unresolved = std::collections::BTreeMap::new();
    let channels = {
        mesh_attribute_channels(&[attribute], 3, &[[0, 1, 2]], &mut unresolved)
            .expect("mesh attribute budget")
    };

    assert!(unresolved.is_empty());
    assert_eq!(channels.len(), 1);
    assert!(matches!(
        wire::field::<cadmpeg_ir::tessellation::ChannelAddressing>(&channels[0], "addressing"),
        cadmpeg_ir::tessellation::ChannelAddressing::Corner { .. }
    ));
    assert_eq!(channels[0].count(), 5);
    assert_eq!(channels[0].indices(), [3, 1, 4]);
    assert_eq!(channels[0].data(), (0..80).collect::<Vec<_>>());
}
