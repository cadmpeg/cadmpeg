// SPDX-License-Identifier: Apache-2.0
//! Synthetic DGN V7 and V8 builders for unit and integration tests.

use std::io::Write;

use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::compound::directory_entry;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::v7::TCB_STANDARD_LEN;

const CFB_SECTOR: usize = 512;
const CFB_MINI_SECTOR: usize = 64;
const CFB_MINI_CUTOFF: usize = 4096;
const CFB_FREE: u32 = 0xffff_ffff;
const CFB_END: u32 = 0xffff_fffe;
const CFB_FAT: u32 = 0xffff_fffd;

pub(crate) struct CfbNode<'a> {
    pub(crate) name: &'a str,
    pub(crate) payload: Option<&'a [u8]>,
    pub(crate) children: Vec<CfbNode<'a>>,
}

impl<'a> CfbNode<'a> {
    pub(crate) fn stream(name: &'a str, payload: &'a [u8]) -> Self {
        Self {
            name,
            payload: Some(payload),
            children: Vec::new(),
        }
    }

    pub(crate) fn storage(name: &'a str, children: Vec<CfbNode<'a>>) -> Self {
        Self {
            name,
            payload: None,
            children,
        }
    }
}

struct FlatEntry<'a> {
    name: &'a str,
    object_type: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

fn insert_siblings<'a>(
    nodes: &[CfbNode<'a>],
    entries: &mut Vec<FlatEntry<'a>>,
    alloc_stream: &mut dyn FnMut(&[u8]) -> u32,
) -> u32 {
    if nodes.is_empty() {
        return CFB_FREE;
    }
    let mut sorted: Vec<&CfbNode<'a>> = nodes.iter().collect();
    sorted.sort_by(|a, b| {
        let a_units: Vec<u16> = a.name.to_uppercase().encode_utf16().collect();
        let b_units: Vec<u16> = b.name.to_uppercase().encode_utf16().collect();
        (a_units.len(), a_units).cmp(&(b_units.len(), b_units))
    });
    let mut ids = Vec::with_capacity(sorted.len());
    for node in sorted {
        let id = u32::try_from(entries.len()).unwrap();
        let (object_type, start, size) = match node.payload {
            Some(bytes) => (
                2_u8,
                alloc_stream(bytes),
                u64::try_from(bytes.len()).unwrap(),
            ),
            None => (1_u8, 0_u32, 0_u64),
        };
        entries.push(FlatEntry {
            name: node.name,
            object_type,
            left: CFB_FREE,
            right: CFB_FREE,
            child: CFB_FREE,
            start,
            size,
        });
        if !node.children.is_empty() {
            let child_root = insert_siblings(&node.children, entries, alloc_stream);
            entries[usize::try_from(id).unwrap()].child = child_root;
        }
        ids.push(id);
    }
    build_balanced_tree(&ids, entries)
}

fn build_balanced_tree(ids: &[u32], entries: &mut [FlatEntry<'_>]) -> u32 {
    if ids.is_empty() {
        return CFB_FREE;
    }
    let mid = ids.len() / 2;
    let id = ids[mid];
    let left = build_balanced_tree(&ids[..mid], entries);
    let right = build_balanced_tree(&ids[mid + 1..], entries);
    let slot = &mut entries[usize::try_from(id).unwrap()];
    slot.left = left;
    slot.right = right;
    id
}

pub(crate) fn build_cfb(root_children: &[CfbNode<'_>]) -> Vec<u8> {
    let mut entries: Vec<FlatEntry<'_>> = vec![FlatEntry {
        name: "Root Entry",
        object_type: 5,
        left: CFB_FREE,
        right: CFB_FREE,
        child: CFB_FREE,
        start: CFB_END,
        size: 0,
    }];

    let mut sectors: Vec<[u8; CFB_SECTOR]> = Vec::new();
    let mut fat: Vec<u32> = Vec::new();
    let mut mini_data: Vec<u8> = Vec::new();
    let mut mini_fat: Vec<u32> = Vec::new();

    let alloc_regular =
        |data: &[u8], sectors: &mut Vec<[u8; CFB_SECTOR]>, fat: &mut Vec<u32>| -> u32 {
            if data.is_empty() {
                return CFB_END;
            }
            let first = u32::try_from(sectors.len()).unwrap();
            let chunks = data.chunks(CFB_SECTOR);
            let count = chunks.len();
            for (i, chunk) in chunks.enumerate() {
                let mut buf = [0_u8; CFB_SECTOR];
                buf[..chunk.len()].copy_from_slice(chunk);
                let idx = u32::try_from(sectors.len()).unwrap();
                sectors.push(buf);
                let next = if i + 1 < count { idx + 1 } else { CFB_END };
                fat.push(next);
            }
            first
        };

    let alloc_mini = |data: &[u8], mini_data: &mut Vec<u8>, mini_fat: &mut Vec<u32>| -> u32 {
        if data.is_empty() {
            return CFB_END;
        }
        let first = u32::try_from(mini_fat.len()).unwrap();
        let chunks = data.chunks(CFB_MINI_SECTOR);
        let count = chunks.len();
        for (i, chunk) in chunks.enumerate() {
            let idx = u32::try_from(mini_fat.len()).unwrap();
            mini_data.extend_from_slice(chunk);
            if chunk.len() < CFB_MINI_SECTOR {
                mini_data.resize(mini_data.len() + (CFB_MINI_SECTOR - chunk.len()), 0);
            }
            let next = if i + 1 < count { idx + 1 } else { CFB_END };
            mini_fat.push(next);
        }
        first
    };

    let mut alloc_stream = |bytes: &[u8]| -> u32 {
        if bytes.len() < CFB_MINI_CUTOFF {
            alloc_mini(bytes, &mut mini_data, &mut mini_fat)
        } else {
            alloc_regular(bytes, &mut sectors, &mut fat)
        }
    };

    entries[0].child = insert_siblings(root_children, &mut entries, &mut alloc_stream);

    if !mini_data.is_empty() {
        entries[0].start = alloc_regular(&mini_data, &mut sectors, &mut fat);
        entries[0].size = u64::try_from(mini_data.len()).unwrap();
    }

    let (mini_fat_start, mini_fat_count) = if mini_fat.is_empty() {
        (CFB_END, 0_u32)
    } else {
        let mut mf_bytes = Vec::with_capacity(mini_fat.len() * 4);
        for val in &mini_fat {
            mf_bytes.extend_from_slice(&val.to_le_bytes());
        }
        let rem = mf_bytes.len() % CFB_SECTOR;
        if rem != 0 {
            for _ in 0..((CFB_SECTOR - rem) / 4) {
                mf_bytes.extend_from_slice(&CFB_FREE.to_le_bytes());
            }
        }
        let count = u32::try_from(mf_bytes.len() / CFB_SECTOR).unwrap();
        let start = alloc_regular(&mf_bytes, &mut sectors, &mut fat);
        (start, count)
    };

    let dir_sectors = entries.len().div_ceil(4);
    let mut dir_bytes = vec![0_u8; dir_sectors * CFB_SECTOR];
    for slot in dir_bytes.chunks_exact_mut(128) {
        slot[68..80].fill(0xff);
    }
    for (idx, entry) in entries.iter().enumerate() {
        directory_entry(
            &mut dir_bytes,
            idx,
            entry.name,
            entry.object_type,
            entry.child,
            entry.start,
            entry.size,
        );
        let base = idx * 128;
        put_u32(&mut dir_bytes, base + 68, entry.left);
        put_u32(&mut dir_bytes, base + 72, entry.right);
    }
    let dir_start = alloc_regular(&dir_bytes, &mut sectors, &mut fat);

    let entries_per_fat = CFB_SECTOR / 4;
    let mut fat_sectors_count = fat.len().div_ceil(entries_per_fat).max(1);
    while (fat.len() + fat_sectors_count).div_ceil(entries_per_fat) > fat_sectors_count {
        fat_sectors_count += 1;
    }
    let mut fat_sector_ids = Vec::with_capacity(fat_sectors_count);
    for _ in 0..fat_sectors_count {
        let id = u32::try_from(sectors.len()).unwrap();
        fat_sector_ids.push(id);
        sectors.push([0xff_u8; CFB_SECTOR]);
        fat.push(CFB_FAT);
    }
    for (fat_idx, &sector_id) in fat_sector_ids.iter().enumerate() {
        let start = fat_idx * entries_per_fat;
        let sec = &mut sectors[usize::try_from(sector_id).unwrap()];
        sec.fill(0xff);
        for slot in 0..entries_per_fat {
            if let Some(&val) = fat.get(start + slot) {
                put_u32(sec, slot * 4, val);
            }
        }
    }

    let mut out = vec![0_u8; CFB_SECTOR * (1 + sectors.len())];
    out[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut out, 24, 0x003e);
    put_u16(&mut out, 26, 3);
    put_u16(&mut out, 28, 0xfffe);
    put_u16(&mut out, 30, 9);
    put_u16(&mut out, 32, 6);
    put_u32(&mut out, 44, u32::try_from(fat_sector_ids.len()).unwrap());
    put_u32(&mut out, 48, dir_start);
    put_u32(&mut out, 56, u32::try_from(CFB_MINI_CUTOFF).unwrap());
    put_u32(&mut out, 60, mini_fat_start);
    put_u32(&mut out, 64, mini_fat_count);
    put_u32(&mut out, 68, CFB_END);
    put_u32(&mut out, 72, 0);
    for index in 0..109 {
        let val = fat_sector_ids.get(index).copied().unwrap_or(CFB_FREE);
        put_u32(&mut out, 76 + index * 4, val);
    }
    for (i, sec) in sectors.iter().enumerate() {
        let off = (i + 1) * CFB_SECTOR;
        out[off..off + CFB_SECTOR].copy_from_slice(sec);
    }
    out
}

/// Encodes an IEEE-754 `f64` as an 8-byte VAX D-float (for synthetic TCB tests).
pub(crate) fn f64_to_vax_d_float(value: f64) -> [u8; 8] {
    if value == 0.0 || !value.is_finite() {
        return [0_u8; 8];
    }
    let bits = value.to_bits();
    let sign = u16::try_from((bits >> 63) & 1).unwrap();
    let ieee_exp = i32::try_from((bits >> 52) & 0x7FF).unwrap();
    let mant52 = bits & ((1_u64 << 52) - 1);
    let raw_exp = ieee_exp - 1023 + 129;
    if raw_exp <= 0 || raw_exp > 255 {
        return [0_u8; 8];
    }
    let mant55 = mant52 << 3;
    let raw_exp_u16 = u16::try_from(raw_exp).unwrap();
    let mant_hi = u16::try_from((mant55 >> 48) & 0x7F).unwrap();
    let w0 = (sign << 15) | (raw_exp_u16 << 7) | mant_hi;
    let w1 = u16::try_from((mant55 >> 32) & 0xFFFF).unwrap();
    let w2 = u16::try_from((mant55 >> 16) & 0xFFFF).unwrap();
    let w3 = u16::try_from(mant55 & 0xFFFF).unwrap();
    let mut out = [0_u8; 8];
    out[0..2].copy_from_slice(&w0.to_le_bytes());
    out[2..4].copy_from_slice(&w1.to_le_bytes());
    out[4..6].copy_from_slice(&w2.to_le_bytes());
    out[6..8].copy_from_slice(&w3.to_le_bytes());
    out
}

pub(crate) fn write_me_u32(buf: &mut [u8], offset: usize, value: u32) {
    let hi = u16::try_from(value >> 16).unwrap();
    let lo = u16::try_from(value & 0xFFFF).unwrap();
    buf[offset..offset + 2].copy_from_slice(&hi.to_le_bytes());
    buf[offset + 2..offset + 4].copy_from_slice(&lo.to_le_bytes());
}

pub(crate) fn build_v7_tcb(
    is_3d: bool,
    sub_per_master: u32,
    uor_per_sub: u32,
    master_unit: [u8; 2],
    sub_unit: [u8; 2],
    origin_uor: [f64; 3],
) -> Vec<u8> {
    let mut tcb = vec![0_u8; TCB_STANDARD_LEN];
    let w0: u16 = (9 << 8) | 8;
    let wtf = u16::try_from((TCB_STANDARD_LEN / 2) - 2).unwrap();
    tcb[0..2].copy_from_slice(&w0.to_le_bytes());
    tcb[2..4].copy_from_slice(&wtf.to_le_bytes());
    write_me_u32(&mut tcb, 1112, sub_per_master);
    write_me_u32(&mut tcb, 1116, uor_per_sub);
    tcb[1120..1122].copy_from_slice(&master_unit);
    tcb[1122..1124].copy_from_slice(&sub_unit);
    if is_3d {
        tcb[1214] |= 0x40;
    }
    for (axis, offset) in [1240, 1248, 1256].into_iter().enumerate() {
        let enc = f64_to_vax_d_float(origin_uor[axis]);
        tcb[offset..offset + 8].copy_from_slice(&enc);
    }
    tcb
}

pub(crate) fn build_v7_element(etype: u8, level: u8, deleted: bool, wtf: u16) -> Vec<u8> {
    let mut w0: u16 = (u16::from(etype & 0x7F) << 8) | u16::from(level & 0x3F);
    if deleted {
        w0 |= 0x8000;
    }
    let byte_len = (usize::from(wtf) + 2) * 2;
    let mut out = vec![0_u8; byte_len];
    out[0..2].copy_from_slice(&w0.to_le_bytes());
    out[2..4].copy_from_slice(&wtf.to_le_bytes());
    out
}

pub(crate) fn synthetic_v7_document(is_3d: bool, with_eof: bool) -> Vec<u8> {
    let mut doc = build_v7_tcb(is_3d, 10, 1000, *b"mu", *b"su", [10_000.0, -20_000.0, 0.0]);
    // Color table (type 5) + graphic line (type 3) + graphic shape (type 6) + deleted line (type 3).
    doc.extend_from_slice(&build_v7_element(5, 2, false, 112));
    doc.extend_from_slice(&build_v7_element(3, 2, false, 24));
    doc.extend_from_slice(&build_v7_element(6, 2, false, 45));
    doc.extend_from_slice(&build_v7_element(3, 2, true, 24));
    if with_eof {
        doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    }
    doc
}

pub(crate) fn zlib_compress(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("zlib write");
    encoder.finish().expect("zlib finish")
}

pub(crate) fn build_v8_header_stream(version_word: u32) -> Vec<u8> {
    let mut payload = vec![0_u8; 0x150];
    payload[0x114..0x118].copy_from_slice(&version_word.to_le_bytes());
    let mut out = vec![0_u8; 20];
    out[0..4].copy_from_slice(&[0x01, 0x00, 0x04, 0x00]);
    out.extend_from_slice(&zlib_compress(&payload));
    out
}

fn push_model_text_record(buf: &mut Vec<u8>, field_id: u32, text: &str) {
    let mut value = vec![0xFF, 0xFD];
    for unit in text.encode_utf16() {
        value.extend_from_slice(&unit.to_le_bytes());
    }
    let tag: u16 = 0x1007;
    buf.extend_from_slice(&tag.to_le_bytes());
    buf.extend_from_slice(&0x56D2_u16.to_le_bytes());
    buf.extend_from_slice(&field_id.to_le_bytes());
    buf.extend_from_slice(&u32::try_from(value.len()).unwrap().to_le_bytes());
    buf.extend_from_slice(&value);
}

pub(crate) fn build_v8_model_header(
    name: &str,
    description: &str,
    master_unit: &str,
    sub_unit: &str,
) -> Vec<u8> {
    let mut payload = vec![0_u8; 0x1000];
    payload.extend_from_slice(&[0_u8; 0x20]);
    push_model_text_record(&mut payload, 1, name);
    push_model_text_record(&mut payload, 2, description);
    push_model_text_record(&mut payload, 19, master_unit);
    push_model_text_record(&mut payload, 20, sub_unit);
    zlib_compress(&payload)
}

pub(crate) fn build_dib_2x2_bgr() -> Vec<u8> {
    // 40-byte BITMAPINFOHEADER + 2 rows * 8 bytes (padded to 4-byte stride for 2x2 24bpp).
    let mut dib = vec![0_u8; 40 + 16];
    dib[0..4].copy_from_slice(&40_u32.to_le_bytes());
    dib[4..8].copy_from_slice(&2_i32.to_le_bytes());
    dib[8..12].copy_from_slice(&2_i32.to_le_bytes());
    dib[12..14].copy_from_slice(&1_u16.to_le_bytes());
    dib[14..16].copy_from_slice(&24_u16.to_le_bytes());
    dib[20..24].copy_from_slice(&16_u32.to_le_bytes());
    dib
}

pub(crate) fn build_ole_property_set(fmtid: &[u8; 16], props: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let section_offset = 48_u32;
    let header_and_list = 8 + props.len() * 8;
    let mut section_body = Vec::new();
    let mut list = Vec::new();
    for (pid, value) in props {
        let value_off = u32::try_from(header_and_list + section_body.len()).unwrap();
        list.extend_from_slice(&pid.to_le_bytes());
        list.extend_from_slice(&value_off.to_le_bytes());
        section_body.extend_from_slice(value);
        while section_body.len() % 4 != 0 {
            section_body.push(0);
        }
    }
    let section_len = u32::try_from(header_and_list + section_body.len()).unwrap();

    let mut out = Vec::new();
    out.extend_from_slice(&0xFFFE_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0x0002_0005_u32.to_le_bytes());
    out.extend_from_slice(&[0_u8; 16]);
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(fmtid);
    out.extend_from_slice(&section_offset.to_le_bytes());
    out.extend_from_slice(&section_len.to_le_bytes());
    out.extend_from_slice(&u32::try_from(props.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&list);
    out.extend_from_slice(&section_body);
    out
}

pub(crate) fn vt_i2(value: i16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out
}

pub(crate) fn vt_lpwstr(text: &str) -> Vec<u8> {
    let mut units: Vec<u16> = text.encode_utf16().collect();
    units.push(0);
    let mut out = Vec::new();
    out.extend_from_slice(&31_u32.to_le_bytes());
    out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

pub(crate) fn vt_cf_dib(dib: &[u8]) -> Vec<u8> {
    let cb = u32::try_from(4 + 4 + dib.len()).unwrap();
    let mut out = Vec::new();
    out.extend_from_slice(&71_u32.to_le_bytes());
    out.extend_from_slice(&cb.to_le_bytes());
    out.extend_from_slice(&(-1_i32).to_le_bytes());
    out.extend_from_slice(&8_u32.to_le_bytes());
    out.extend_from_slice(dib);
    out
}

pub(crate) fn synthetic_v8_document(include_preview: bool) -> Vec<u8> {
    let mut si_props = vec![
        (1, vt_i2(1200)),
        (2, vt_lpwstr("Sample Design")),
        (4, vt_lpwstr("Test Author")),
        (18, vt_lpwstr("Test App 1.0")),
    ];
    if include_preview {
        si_props.push((17, vt_cf_dib(&build_dib_2x2_bgr())));
    }
    let summary = build_ole_property_set(
        &cadmpeg_container::property_set::SUMMARY_INFORMATION,
        &si_props,
    );
    let doc_summary = build_ole_property_set(
        &cadmpeg_container::property_set::DOCUMENT_SUMMARY_INFORMATION,
        &[(1, vt_i2(1200)), (15, vt_lpwstr("Example Corp"))],
    );
    let dgn_h = build_v8_header_stream(8);
    let dgn_mf = zlib_compress(&[0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let dgn_mh = build_v8_model_header("Default", "Primary model", "m", "mm");
    let mut chunk_g = vec![0_u8; 16];
    chunk_g[0..4].copy_from_slice(&2_u32.to_le_bytes());
    chunk_g.extend_from_slice(&zlib_compress(&[0_u8; 64]));
    let mut chunk_nm = vec![0_u8; 16];
    chunk_nm[0..4].copy_from_slice(&1_u32.to_le_bytes());
    chunk_nm.extend_from_slice(&zlib_compress(&[0_u8; 32]));

    build_cfb(&[
        CfbNode::stream("Dgn~H", &dgn_h),
        CfbNode::stream("Dgn~Mf", &dgn_mf),
        CfbNode::stream("Dgn~S", &[0xFF; 16]),
        CfbNode::storage(
            "Dgn-Md",
            vec![CfbNode::storage(
                "#000000",
                vec![
                    CfbNode::stream("Dgn~Mh", &dgn_mh),
                    CfbNode::storage("Dgn^G", vec![CfbNode::stream("$1", &chunk_g)]),
                ],
            )],
        ),
        CfbNode::storage("Dgn^Nm", vec![CfbNode::stream("$1", &chunk_nm)]),
        CfbNode::stream("\u{5}SummaryInformation", &summary),
        CfbNode::stream("\u{5}DocumentSummaryInformation", &doc_summary),
    ])
}
