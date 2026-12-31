// SPDX-License-Identifier: Apache-2.0
//! Mesh files through the public codec.

use std::io::Cursor;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::ColladaCodec;

fn decode(bytes: &[u8]) -> CadIr {
    ColladaCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode mesh file")
        .into_parts()
        .0
}

#[test]
fn a_collada_scene_applies_its_unit_and_up_axis() {
    let text = r##"<?xml version="1.0"?><COLLADA xmlns="http://www.collada.org/2005/11/COLLADASchema" version="1.4.1"><asset><unit name="centimeter" meter="0.01"/><up_axis>Z_UP</up_axis></asset><library_geometries><geometry id="g"><mesh><source id="p"><float_array id="pa" count="9">0 0 0 1 0 0 0 1 0</float_array><technique_common><accessor source="#pa" count="3" stride="3"/></technique_common></source><vertices id="v"><input semantic="POSITION" source="#p"/></vertices><triangles count="1"><input semantic="VERTEX" source="#v" offset="0"/><p>0 1 2</p></triangles></mesh></geometry></library_geometries><library_visual_scenes><visual_scene id="s"><node><instance_geometry url="#g"/></node></visual_scene></library_visual_scenes><scene><instance_visual_scene url="#s"/></scene></COLLADA>"##;
    let ir = decode(text.as_bytes());
    let points: Vec<Point3> = ir.model.tessellations[0]
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::scalar::FinitePoint3::get)
        .collect();
    assert_eq!(points[1], Point3::new(10.0, 0.0, 0.0));
}
