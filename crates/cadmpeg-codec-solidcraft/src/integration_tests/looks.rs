// SPDX-License-Identifier: Apache-2.0
//! Looks through the whole decode.

use std::io::Cursor;

use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::appearance::{shown_color, stated_color};

use crate::loss::SolidcraftLossCode;
use crate::SolidcraftCodec;

#[test]
fn a_look_with_an_opacity_outside_the_unit_interval_is_opaque_and_is_named() {
    let bytes = crate::test_support::cached_design_editing(|document| {
        document["appearances"] = json!({
            "bodies": {"Body1": {"name": "Custom", "color": [255, 0, 0], "opacity": 1.5}},
            "faces": [{"body": "Body1", "point": [10.0, 0.0, 2.0], "name": "F2:side",
                       "look": {"name": "Blue", "color": [0, 0, 255], "opacity": 0.25}}]
        });
    });
    let result = SolidcraftCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .unwrap();
    let geometry = &result.ir().geometry;
    let body = shown_color(result.ir(), &geometry.bodies[0].id).unwrap();
    assert_eq!(
        (body.r(), body.g(), body.b(), body.a()),
        (1.0, 0.0, 0.0, 1.0)
    );
    let face = geometry
        .faces
        .iter()
        .find_map(|face| stated_color(result.ir(), &face.id))
        .unwrap();
    assert_eq!((face.b(), face.a()), (1.0, 0.25));
    let mut opacities: Vec<_> = result
        .ir()
        .model
        .appearances
        .iter()
        .map(|look| (look.name.as_deref(), look.base_color.unwrap().a()))
        .collect();
    opacities.sort_by_key(|(name, _)| *name);
    assert_eq!(opacities, [(Some("Blue"), 0.25), (Some("Custom"), 1.0)]);
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SolidcraftLossCode::LookOpacityUnread.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(
        losses,
        ["looks whose opacity is not in 0 to 1 are read as opaque: \"Custom\" (1.5)"]
    );
}
