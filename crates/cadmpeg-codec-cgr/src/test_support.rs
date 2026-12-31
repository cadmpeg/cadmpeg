// SPDX-License-Identifier: Apache-2.0
//! Synthetic `V5_CFV2` `.cgr` container builders for tests.

pub(crate) const OUTER_MAGIC: &[u8; 8] = b"V5_CFV2\0";
pub(crate) const DIR_MAGIC: &[u8; 16] = b"CATIA_V5 CB0001\0";
pub(crate) const DIR_END: &[u8] = b"CB__END\0";

#[derive(Clone)]
pub(crate) struct StreamSpec<'a> {
    pub(crate) name: &'a str,
    pub(crate) chunks: Vec<(&'a [u8], u32)>,
    pub(crate) legacy_name: bool,
}

impl<'a> StreamSpec<'a> {
    pub(crate) fn single(name: &'a str, bytes: &'a [u8]) -> Self {
        Self {
            name,
            chunks: vec![(bytes, 0)],
            legacy_name: false,
        }
    }

    pub(crate) fn legacy(name: &'a str, bytes: &'a [u8]) -> Self {
        Self {
            name,
            chunks: vec![(bytes, 0)],
            legacy_name: true,
        }
    }
}

pub(crate) fn build_v5_container(
    streams: &[StreamSpec<'_>],
    preamble: &[u8],
    fill_ff: u8,
    include_end_sentinel: bool,
    trailing_bytes: &[u8],
) -> Vec<u8> {
    let mut out = vec![0_u8; 64];
    out[0..8].copy_from_slice(OUTER_MAGIC);
    out[16..24].fill(fill_ff);
    out[24..56].fill(0);
    out[56..64].copy_from_slice(&[0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]);
    out.extend_from_slice(preamble);

    let mut placements = Vec::with_capacity(streams.len());
    for spec in streams {
        let mut ext_records = Vec::with_capacity(spec.chunks.len());
        let mut log_off = 0_u32;
        for (chunk, trailing_word) in &spec.chunks {
            let phys_off = u32::try_from(out.len()).expect("phys_off fits u32");
            let phys_len = u32::try_from(chunk.len()).expect("phys_len fits u32");
            out.extend_from_slice(chunk);
            ext_records.push((phys_off, phys_len, phys_len, log_off, *trailing_word));
            log_off += phys_len;
        }
        placements.push((spec, log_off, ext_records));
    }

    let dir_offset = u32::try_from(out.len()).expect("dir_offset fits u32");
    out.extend_from_slice(DIR_MAGIC);
    for (spec, logical_len, extents) in placements {
        if !spec.legacy_name {
            let utf16_len = u16::try_from((spec.name.len() + 1) * 2).expect("name len fits u16");
            out.extend_from_slice(&utf16_len.to_le_bytes());
            for b in spec.name.bytes() {
                out.push(b);
                out.push(0);
            }
            out.extend_from_slice(&[0, 0, 0]);
        }
        let ds = out.len();
        out.resize(ds + 84, 0);
        out[ds + 12..ds + 16].copy_from_slice(&logical_len.to_be_bytes());
        if spec.legacy_name {
            let mut at = ds + 0x10;
            for b in spec.name.bytes() {
                out[at] = b;
                out[at + 1] = 0;
                at += 2;
            }
        }
        let count = u32::try_from(extents.len()).expect("extent count fits u32");
        out[ds + 80..ds + 84].copy_from_slice(&count.to_be_bytes());
        for (phys_off, phys_len, log_len, log_off, trailing_word) in extents {
            out.extend_from_slice(&phys_off.to_be_bytes());
            out.extend_from_slice(&phys_len.to_be_bytes());
            out.extend_from_slice(&log_len.to_be_bytes());
            out.extend_from_slice(&log_off.to_be_bytes());
            out.extend_from_slice(&trailing_word.to_be_bytes());
        }
    }
    if include_end_sentinel {
        out.extend_from_slice(DIR_END);
    }
    let dir_length = u32::try_from(out.len() - usize::try_from(dir_offset).expect("usize"))
        .expect("dir_length fits u32");
    out.extend_from_slice(trailing_bytes);
    out[8..12].copy_from_slice(&dir_offset.to_be_bytes());
    out[12..16].copy_from_slice(&dir_length.to_be_bytes());
    out
}

pub(crate) fn simple_cgr(scene_graph: &[u8]) -> Vec<u8> {
    build_v5_container(
        &[
            StreamSpec::single("Header", b"hdr-payload"),
            StreamSpec::single("SceneGraph", scene_graph),
        ],
        &[],
        0xff,
        true,
        &[],
    )
}

pub(crate) type PropertyEntrySpec<'a> = (&'a str, u32, &'a [u8]);
pub(crate) type PropertySetSpec<'a> = (&'a str, &'a [PropertyEntrySpec<'a>]);

pub(crate) fn build_property_sets(big_endian: bool, sets: &[PropertySetSpec<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    if big_endian {
        out.extend_from_slice(&[0x00, 0x00, 0x01]);
    } else {
        out.extend_from_slice(&[0x01, 0x01, 0x00]);
    }
    let push_u16 = |buf: &mut Vec<u8>, v: u16| {
        if big_endian {
            buf.extend_from_slice(&v.to_be_bytes());
        } else {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    };
    let push_u32 = |buf: &mut Vec<u8>, v: u32| {
        if big_endian {
            buf.extend_from_slice(&v.to_be_bytes());
        } else {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    };
    push_u32(&mut out, u32::try_from(sets.len()).expect("sets"));
    for (set_name, props) in sets {
        push_u16(&mut out, u16::try_from(set_name.len()).expect("set name"));
        out.extend_from_slice(set_name.as_bytes());
        if *set_name == "CATPreview" {
            continue;
        }
        push_u32(&mut out, u32::try_from(props.len()).expect("props"));
        for (key, type_code, raw_value) in *props {
            push_u16(&mut out, u16::try_from(key.len()).expect("key"));
            out.extend_from_slice(key.as_bytes());
            push_u32(&mut out, *type_code);
            if *type_code == 14 {
                push_u32(&mut out, u32::try_from(raw_value.len()).expect("val len"));
            }
            out.extend_from_slice(raw_value);
        }
    }
    out
}

pub(crate) fn minimal_jpeg_stream(width: u16, height: u16, components: u8) -> Vec<u8> {
    let mut out = vec![0x00, 0x00, 0x00, 0x00, 0xff, 0xd8];
    // Lf = 8 + 3 * Nf (ITU-T T.81, B.2.2).
    let length = 8_u16 + 3 * u16::from(components);
    out.extend_from_slice(&[0xff, 0xc0]);
    out.extend_from_slice(&length.to_be_bytes());
    out.push(0x08);
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.push(components);
    for component in 1..=components {
        out.extend_from_slice(&[component, 0x11, 0x00]);
    }
    out.extend_from_slice(&[0xff, 0xda, 0x00, 0x02, 0xab, 0xcd]);
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

pub(crate) fn finjpl_segment(type_word: u32, name: &str, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"FINJPL  ");
    out.extend_from_slice(&type_word.to_be_bytes());
    out.extend_from_slice(&u32::try_from(name.len()).expect("name len").to_be_bytes());
    out.push(0);
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(body);
    out
}

pub(crate) fn storage_property_block(target: &str, identity: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let atom = |buf: &mut Vec<u8>, text: &str| {
        buf.push(0x34);
        buf.push(u8::try_from(text.len()).expect("atom len"));
        buf.extend_from_slice(text.as_bytes());
    };
    atom(&mut out, "CATStorageProperty");
    out.extend_from_slice(&[0x80, 0x01, 0, 0, 0, 0]);
    out.extend_from_slice(&[0x22, 0x0c, 0, 0, 0, 0x34, 0x01, 0x01, 0x00]);
    atom(&mut out, "CATUnicodeString");
    out.extend_from_slice(&[0xa0, 0x02, 0, 0, 0, 0]);
    atom(&mut out, "CATIA");
    out.push(0x9f);
    out.extend_from_slice(&[0xa0, 0x02, 0, 0, 0, 0]);
    atom(&mut out, target);
    out.push(0x9f);
    if identity {
        out.extend_from_slice(&[0x3b, 0x10]);
        out.extend_from_slice(&[0_u8; 16]);
    } else {
        out.extend_from_slice(&[0x11, 0x22, 0x33, 0x44]);
    }
    out
}

pub(crate) fn bagrep_node(has_sphere: bool, visible: bool, children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x04, 0xfd, 0xff]);
    out.extend_from_slice(&u32::from(has_sphere).to_be_bytes());
    out.extend_from_slice(&[0_u8; 21]);
    out.extend_from_slice(&42_u32.to_le_bytes());
    out.extend_from_slice(&[0xff, 0x03]);
    out.push(u8::from(visible));
    out.extend_from_slice(&[0x00, 0x00, 0x00]);
    out.extend_from_slice(
        &u32::try_from(children.len())
            .expect("children")
            .to_le_bytes(),
    );
    for child in children {
        out.extend_from_slice(child);
    }
    out
}

pub(crate) fn bagrep_tree(root: &[u8]) -> Vec<u8> {
    let mut out = vec![0xa3, 0xff, 0x00, 0x00, 0x00, 0x00];
    out.extend_from_slice(root);
    out
}

pub(crate) fn rep3d_child(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x00, 0x95, u8::try_from(payload.len()).expect("short len")];
    out.extend_from_slice(payload);
    out
}

pub(crate) fn nested_bagrep_child(node: &[u8]) -> Vec<u8> {
    let mut out = vec![0x00, 0x62];
    out.extend_from_slice(node);
    out
}

pub(crate) fn aux_child(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x00, 0x64, 0xff];
    let abs_len = u32::try_from(payload.len() + 6).expect("aux len");
    let raw_len = u32::try_from(0x1_0000_0000_u64 - u64::from(abs_len)).expect("raw_len");
    out.extend_from_slice(&raw_len.to_le_bytes());
    out.extend_from_slice(payload);
    out
}
