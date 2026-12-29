// SPDX-License-Identifier: Apache-2.0
//! The mesh that a `Mesh` scope stores in its Design stream.

use std::io::Cursor;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{rows, wire};
use crate::test_support::inline_mesh_fixture::{
    f3d_with_inline_mesh, f3d_with_inline_mesh_versions, POSITIONS, TRIANGLES,
};
use crate::F3dCodec;

fn decode(count: u32, named: Option<u32>) -> DecodeResult {
    let bytes = f3d_with_inline_mesh(count, named);
    F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design")
}

fn feature(result: &DecodeResult) -> Value {
    let ir = wire(result.ir());
    let [feature] = rows(&ir["design"]["features"]) else {
        panic!("one feature: {:#?}", result.report().losses)
    };
    feature.clone()
}

fn assumptions(result: &DecodeResult) -> [usize; 2] {
    [
        F3dLossCode::MeshInlineFrameAssumed,
        F3dLossCode::MeshInlineCurrentAssumed,
    ]
    .map(|code| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    })
}

#[test]
fn a_mesh_scope_contributes_the_triangles_of_its_design_stream() {
    let result = decode(1, None);
    let [mesh] = result.ir().model.tessellations.as_slice() else {
        panic!("one mesh: {:#?}", result.report().losses)
    };
    let vertices = mesh
        .vertices()
        .iter()
        .map(|point| {
            let point = point.get();
            [point.x, point.y, point.z]
        })
        .collect::<Vec<_>>();
    assert_eq!(
        vertices,
        POSITIONS.map(|point| point.map(|value| f64::from(value) * 10.0))
    );
    assert_eq!(mesh.triangles(), TRIANGLES);
    let operation = &feature(&result)["definition"]["operation"];
    assert_eq!(operation["kind"], "stored", "{operation}");
    assert_eq!(
        operation["value"]["tessellations"],
        cadmpeg_core::json!([mesh.id.as_str()]),
        "{operation}"
    );
    assert_eq!(assumptions(&result), [1, 1]);
}

#[test]
fn a_mesh_scope_that_does_not_name_the_mesh_record_keeps_its_native_feature() {
    for (count, named) in [(0, None), (2, None), (1, Some(1411))] {
        let result = decode(count, named);
        assert!(result.ir().model.tessellations.is_empty());
        let operation = &feature(&result)["definition"]["operation"];
        assert_ne!(operation["kind"], "stored", "{operation}");
        assert_eq!(assumptions(&result), [0, 0]);
    }
}

#[test]
fn a_mesh_of_another_type_version_is_reported() {
    for (versions, record) in [([1, 9], None), ([2, 9], Some(1400)), ([1, 10], Some(1410))] {
        let bytes = f3d_with_inline_mesh_versions(1, None, versions);
        let result = F3dCodec
            .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
            .expect("decode the generated design");
        assert_eq!(
            result.ir().model.tessellations.len(),
            usize::from(record.is_none())
        );
        let mut unread = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::MeshInlineUndecoded.kind());
        assert_eq!(unread.next().is_some(), record.is_some());
        assert!(unread.next().is_none());
    }
}

#[test]
fn a_mesh_record_with_a_broken_layout_is_reported() {
    let mut bytes = f3d_with_inline_mesh(1, None);
    let mut source = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut content = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut content).unwrap();
        if name.contains("Design") && name.ends_with("BulkStream.dat") {
            let needle = 1410_u32.to_le_bytes();
            let at = content
                .windows(11)
                .position(|w| {
                    w[..4] == 3_u32.to_le_bytes()
                        && w[4..7].iter().all(u8::is_ascii_digit)
                        && w[7..11] == needle
                })
                .expect("inline mesh header");
            content[at + 109..at + 113].copy_from_slice(&u32::MAX.to_le_bytes());
        }
        zip.start_file(name, options).unwrap();
        std::io::Write::write_all(&mut zip, &content).unwrap();
    }
    bytes = zip.finish().unwrap().into_inner();
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    assert!(result.ir().model.tessellations.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::MeshInlineUndecoded.kind()));
}
