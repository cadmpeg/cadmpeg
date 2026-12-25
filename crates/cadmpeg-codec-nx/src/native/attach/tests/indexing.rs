// SPDX-License-Identifier: Apache-2.0

use crate::native::attach::segment_binding_body_indexes;
use cadmpeg_test_support::ids::mint;

#[test]
fn segment_body_index_groups_bodies_by_object_and_binding() {
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let body = mint::<cadmpeg_ir::ids::BodyId>("nx:s2:body#3");
    ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
        id: body.clone(),
        kind: cadmpeg_ir::topology::BodyKind::Solid,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    let binding = crate::native::segments::SegmentBodyBinding {
        id: "binding".into(),
        stream_link: "stream".into(),
        stream_ordinal: 2,
        stream_kind: crate::parasolid::StreamKind::Partition,
        body_object_index: 10,
        body_alias_object_index: 11,
        stream_role: 0,
        source_offset: 0,
    };

    ({
        let bindings = [binding];
        let indexes = segment_binding_body_indexes(&ir, &bindings).unwrap();
        assert_eq!(
            indexes.by_object[&10].as_slice(),
            std::slice::from_ref(&body)
        );
        assert_eq!(
            indexes.by_object[&11].as_slice(),
            std::slice::from_ref(&body)
        );
        assert_eq!(indexes.by_binding["binding"], [body]);
    });
}
