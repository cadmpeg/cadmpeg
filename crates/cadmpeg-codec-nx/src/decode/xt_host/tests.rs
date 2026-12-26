// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the state that the NX host applies to a decoded part.

use std::collections::BTreeMap;

use cadmpeg_ir::topology::Color;
use cadmpeg_ir::AnnotationBuilder;

use super::attach_stated_colors;

#[test]
fn a_stated_color_replaces_the_color_of_a_parasolid_attribute() {
    let gray = |level| Color::new(level, level, level, 1.0).expect("a color");
    let [attribute, body_color, own] = [0.25, 0.5, 0.75].map(gray);
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example cube");
    ir.geometry.bodies[0].color = Some(attribute);
    for face in &mut ir.geometry.faces {
        face.color = Some(attribute);
    }
    let faces = [0, 1].map(|index: usize| ir.geometry.faces[index].id.clone());
    let [with_own, of_the_body] = faces;
    let body = ir.geometry.bodies[0].id.clone();
    attach_stated_colors(
        &mut ir,
        &mut AnnotationBuilder::new(),
        &BTreeMap::from([(body, body_color)]),
        &BTreeMap::from([(with_own, Some(own)), (of_the_body, None)]),
    )
    .expect("the cube takes the colors");
    assert_eq!(ir.geometry.bodies[0].color, Some(body_color));
    let colors: Vec<_> = ir.geometry.faces.iter().map(|face| face.color).collect();
    assert_eq!(colors[..3], [Some(own), None, Some(attribute)]);
}
