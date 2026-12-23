// SPDX-License-Identifier: Apache-2.0
//! Tests for unselected object-stream body groups (`catia.md` §3.1).

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::container::{DIR_MAGIC, OUTER_MAGIC};
use crate::loss::CatiaLossCode;
use crate::test_support::test_b5::{
    append_b5_record, b5_closed_triangle_stream_with_native_vertex_chain, b5_object_ref,
};
use crate::test_support::test_container::{descriptor, framed_container_declaration};
use crate::CatiaCodec;

fn references(ids: &[u32]) -> Vec<u8> {
    let count = 0x80 + u8::try_from(ids.len()).expect("count");
    let mut payload = vec![count];
    payload.extend(ids.iter().copied().flat_map(b5_object_ref));
    payload
}

fn append_group(bytes: &mut Vec<u8>, id: u32, faces: &[u32]) {
    append_b5_record(bytes, 0x5b, id, &references(&[id + 1]));
    append_b5_record(bytes, 0x65, id + 1, &references(&[id + 2]));
    append_b5_record(bytes, 0x60, id + 2, &references(&[id + 3]));
    append_b5_record(bytes, 0x61, id + 3, &references(faces));
}

#[test]
fn object_stream_omitted_closed_group_charges_unselected_bodies_retained() {
    let mut main = b5_closed_triangle_stream_with_native_vertex_chain();
    append_group(&mut main, 900, &[500]);
    append_group(&mut main, 910, &[500]);
    let surf = [0_u8];

    let inner_main_off = 16_u32;
    let inner_surf_off = inner_main_off + u32::try_from(main.len()).unwrap();
    let inner_dir_rel = inner_surf_off + u32::try_from(surf.len()).unwrap();
    let mut inner_dir = DIR_MAGIC.to_vec();
    inner_dir.extend(descriptor(
        "MainDataStream",
        inner_main_off,
        u32::try_from(main.len()).unwrap(),
    ));
    inner_dir.extend(descriptor(
        "SurfacicReps",
        inner_surf_off,
        u32::try_from(surf.len()).unwrap(),
    ));
    inner_dir.extend(b"CB__END");
    let mut inner = OUTER_MAGIC.to_vec();
    inner.extend(inner_dir_rel.to_be_bytes());
    inner.extend(u32::try_from(inner_dir.len()).unwrap().to_be_bytes());
    inner.extend(&main);
    inner.extend(&surf);
    inner.extend(&inner_dir);

    let declaration = framed_container_declaration(
        [0x01, 0x00, 0x03, 0x00],
        2,
        "CATSeeBodyCont",
        "CATSeeBodyCont",
        [0x4bbc_295c, 0x0000_1048, 0x62eb_7b6f, 0x0000_1825],
    );
    let uuid = "4bbc295c_1048_62eb7b6f_1825";
    let contents = format!("Cont_{uuid}");
    let mut metadata = vec![0; 12];
    metadata[4..8].copy_from_slice(&15_u32.to_be_bytes());
    metadata[8..12].copy_from_slice(&3_u32.to_be_bytes());
    for (identity, prefix, name) in [
        (18_u32, true, "CATPropertySets"),
        (17, true, "CATStorageProperty"),
        (16, false, contents.as_str()),
    ] {
        let mut value = Vec::new();
        if prefix {
            value.extend(3_u16.to_be_bytes());
        }
        for unit in name.encode_utf16().chain(std::iter::once(0)) {
            value.extend(unit.to_be_bytes());
        }
        metadata.extend(u32::try_from(14 + value.len()).unwrap().to_be_bytes());
        metadata.extend(identity.to_be_bytes());
        metadata.extend(2_u16.to_be_bytes());
        metadata.extend(u32::try_from(value.len()).unwrap().to_be_bytes());
        metadata.extend(value);
    }
    let metadata_len = u32::try_from(metadata.len()).unwrap();
    metadata[..4].copy_from_slice(&metadata_len.to_be_bytes());

    let mut shown = Vec::new();
    for word in [1_u32, 900, 0, 0, 0, 0] {
        shown.extend(word.to_le_bytes());
    }

    let data_off = 16_u32;
    let meta_off = data_off + u32::try_from(declaration.len()).unwrap();
    let shown_off = meta_off + metadata_len;
    let inner_off = shown_off + u32::try_from(shown.len()).unwrap();
    let dir_off = inner_off + u32::try_from(inner.len()).unwrap();

    let mut dir = DIR_MAGIC.to_vec();
    for (name, offset, size) in [
        ("Data", data_off, u32::try_from(declaration.len()).unwrap()),
        (uuid, meta_off, metadata_len),
        (
            contents.as_str(),
            shown_off,
            u32::try_from(shown.len()).unwrap(),
        ),
        ("Inner", inner_off, u32::try_from(inner.len()).unwrap()),
    ] {
        dir.extend(u16::try_from(name.len() * 2 + 2).unwrap().to_le_bytes());
        for unit in name.encode_utf16() {
            dir.extend(unit.to_le_bytes());
        }
        dir.extend([0, 0, 0]);
        let mut frame = descriptor("", offset, size);
        frame[16..80].fill(0);
        dir.extend(frame);
    }
    dir.extend(b"CB__END");

    let mut file = OUTER_MAGIC.to_vec();
    file.extend(dir_off.to_be_bytes());
    file.extend(u32::try_from(dir.len()).unwrap().to_be_bytes());
    file.extend(declaration);
    file.extend(metadata);
    file.extend(shown);
    file.extend(inner);
    file.extend(dir);

    let decoded = CatiaCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .expect("decode object stream with omitted group");
    let loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == CatiaLossCode::TopologyUnselectedBodiesRetained.kind())
        .expect("expected topology.unselected-bodies-retained");
    assert_eq!(loss.count, Some(1));
    assert!(loss.message.starts_with("1 "));
    assert!(loss.message.contains("earlier state or a hidden body"));
    assert!(loss.message.contains("retained record"));
}
