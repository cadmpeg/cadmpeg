// SPDX-License-Identifier: Apache-2.0

use super::{
    object_record_with_payload, point_payload, scan_with_objects, ArchiveVersion, ObjectRecord,
    POINT_CLASS,
};
use crate::test_support::test_dump::{mesh_payload, set_identity, MESH_CLASS};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::Color;

fn layer(index: i32, name: &str) -> crate::settings::LayerRecord {
    crate::settings::LayerRecord {
        source: crate::settings::SourceRange { range: 0..1 },
        index,
        iges_level: None,
        render_material_index: -1,
        color: [0; 4],
        name: name.to_owned(),
        description: None,
        visible: true,
        locked: false,
        id: None,
        hierarchy: None,
        linetype_index: None,
        plot: None,
        display_material_id: None,
        no_clipping_planes: None,
        visible_in_new_details: None,
        rendering: None,
        extension_items: Vec::new(),
        embedded_linetype: None,
        embedded_section_style: None,
        per_viewport_settings: Vec::new(),
    }
}

#[test]
fn a_mesh_has_the_effective_colour_of_its_object() {
    let mut scan = scan_with_objects(&[object_record_with_payload(
        ArchiveVersion::V5,
        0x20,
        MESH_CLASS,
        &mesh_payload(),
    )]);
    set_identity(&mut scan, 0, [0x31; 16], "mesh", Some([255, 0, 0, 0]), true);
    let result = crate::decode::decode_for_test(&scan);
    let [mesh] = result.ir().model.tessellations.as_slice() else {
        panic!("one mesh");
    };
    let Meshed::Definition { color, .. } = &mesh.of else {
        panic!("the mesh stands for its object: {:?}", mesh.of);
    };
    assert_eq!(*color, Some(Color::from_rgba8(255, 0, 0, 255)));
}

#[test]
fn objects_that_share_a_uuid_stand_each_on_its_own_layer() {
    let record =
        |at| object_record_with_payload(ArchiveVersion::V5, 1, POINT_CLASS, &point_payload(at));
    let mut scan = scan_with_objects(&[record([1.0, 0.0, 0.0]), record([2.0, 0.0, 0.0])]);
    for (order, key) in ["first", "second"].into_iter().enumerate() {
        set_identity(&mut scan, order, [0x31; 16], key, None, true);
        let index = i32::try_from(order).expect("two layers");
        let layer = layer(index, key);
        let ObjectRecord::Framed(object) = &mut scan.objects[order] else {
            panic!("test object is framed");
        };
        object.identity.layer_index = index;
        object.identity.layer = Some(crate::objects::LayerRef {
            id: None,
            name: key.to_owned(),
        });
        scan.metadata.layers.push(layer);
    }
    let result = crate::decode::decode_for_test(&scan);
    let on_layers = result
        .ir()
        .model
        .presentation_layers
        .iter()
        .map(|layer| layer.items.len())
        .collect::<Vec<_>>();
    assert_eq!(on_layers, [1, 1]);
}
