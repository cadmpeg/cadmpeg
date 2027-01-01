// SPDX-License-Identifier: Apache-2.0
//! Mesh files through the public codec.

use std::io::Cursor;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::GltfCodec;

fn decode(bytes: &[u8]) -> CadIr {
    GltfCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode mesh file")
        .into_parts()
        .0
}

#[test]
fn a_gltf_scene_is_read_z_up_in_millimetres() {
    let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"translation":[0,1,0]}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}],"bufferViews":[{"buffer":0,"byteLength":36}],"buffers":[{"byteLength":36,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}]}"#;
    let ir = decode(text.as_bytes());
    let points: Vec<Point3> = ir.model.tessellations[0]
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::scalar::FinitePoint3::get)
        .collect();
    assert_eq!(points[0], Point3::new(0.0, 0.0, 1000.0));
    assert_eq!(points[1], Point3::new(1000.0, 0.0, 1000.0));
    assert_eq!(points[2], Point3::new(0.0, 0.0, 2000.0));
}

#[test]
fn a_damaged_file_is_refused() {
    let read = GltfCodec.decode(
        &mut Cursor::new(b"glTF\x02\0\0\0\xff\xff\xff\xff"),
        &DecodeOptions::default(),
    );
    let empty = read.map_or(true, |read| read.ir().model.tessellations.is_empty());
    assert!(empty);
}

#[test]
fn a_count_beyond_the_buffer_is_refused_for_every_stride() {
    for stride in ["0", "4", "12", "18446744073709551615"] {
        let text = r#"{"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],"nodes":[{"mesh":0}],"meshes":[{"primitives":[{"attributes":{"POSITION":0}}]}],"accessors":[{"bufferView":0,"componentType":5126,"count":1152921504606846976,"type":"VEC3"}],"bufferViews":[{"buffer":0,"byteLength":36,"byteStride":STRIDE}],"buffers":[{"byteLength":36,"uri":"data:application/octet-stream;base64,AAAAAAAAAAAAAAAAAACAPwAAAAAAAAAAAAAAAAAAgD8AAAAA"}]}"#
            .replace("STRIDE", stride);
        let read = GltfCodec.decode(&mut Cursor::new(text.as_bytes()), &DecodeOptions::default());
        assert!(read.is_err(), "stride {stride}");
    }
}
