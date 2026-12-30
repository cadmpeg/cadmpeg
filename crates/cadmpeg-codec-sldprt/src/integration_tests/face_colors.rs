// SPDX-License-Identifier: Apache-2.0
//! Face appearance bindings from native color values.

use std::io::Cursor;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::topology::Color;
use cadmpeg_parasolid::test_support::parasolid::{entity53_color, FACE_COLOR_DEFINITION_ID};

use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::{
    entity51, face_color_definition, owned_triangle, triangle_sheet,
};
use crate::SldprtCodec;

#[test]
fn remote_native_color_values_bind_every_owner_without_display_data() {
    let mut nodes = triangle_sheet(&[owned_triangle(0, 700, 0.0), owned_triangle(300, 701, 2.0)]);
    face_color_definition(&mut nodes);
    for (attribute, face, value) in [(700, 10, 1200), (701, 310, 1201)] {
        nodes.record(&entity51(
            1,
            attribute,
            FACE_COLOR_DEFINITION_ID,
            &[face, 0, 0, 0, 0, value],
        ));
    }
    for (value, color) in [(1200, [0.25, 0.5, 0.75]), (1201, [0.75, 0.5, 0.25])] {
        nodes.record(&entity53_color(value, color));
    }
    let source = sldprt_with_body(&nodes.stream_body());
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert_eq!(decoded.ir().geometry.faces.len(), 2);
    assert!(decoded.ir().model.tessellations.is_empty());
    for (face_number, expected) in [
        (10, Color::new(0.25, 0.5, 0.75, 1.0).unwrap()),
        (310, Color::new(0.75, 0.5, 0.25, 1.0).unwrap()),
    ] {
        let id = format!("sldprt:brep:face#{face_number}");
        let face = decoded
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id.as_str() == id)
            .unwrap();
        assert_eq!(face.color, Some(expected));
        let bindings = decoded
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| binding.target == AppearanceTarget::Face(face.id.clone()).into())
            .collect::<Vec<_>>();
        assert_eq!(bindings.len(), 1);
        let appearance = decoded
            .ir()
            .model
            .appearances
            .iter()
            .find(|appearance| appearance.id == bindings[0].appearance)
            .unwrap();
        assert_eq!(appearance.base_color, Some(expected));
    }
}
