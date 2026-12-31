// SPDX-License-Identifier: Apache-2.0
//! Synthetic Kubotek `KeyCreator` / CADKEY (`.ckd`) and foreign-format test
//! fixtures.

use cadmpeg_container::property_set::{
    DOCUMENT_SUMMARY_INFORMATION, SUMMARY_INFORMATION, USER_DEFINED_PROPERTIES,
};
use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::compound::{compound_fixture, directory_entry};

const CFB_SECTOR: usize = 512;
const CFB_FREE: u32 = 0xffff_ffff;
const CFB_END: u32 = 0xffff_fffe;
const CFB_FAT: u32 = 0xffff_fffd;

/// Builds a synthetic ACIS binary SAB segment (`ACIS BinaryFile ... End-of-ACIS-data`).
pub(crate) fn synthetic_acis_sab(version: u32) -> Vec<u8> {
    let mut out = b"ACIS BinaryFile".to_vec();
    for word in [version, 0, 1, 0] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for s in ["KeyCreator", "ACIS 2024.0", "Synthetic"] {
        out.push(0x07);
        out.push(u8::try_from(s.len()).expect("short string"));
        out.extend_from_slice(s.as_bytes());
    }
    out.extend_from_slice(b"\x0d\x04body\x0c\xff\xff\xff\xff\x11");
    out.extend_from_slice(b"\x0d\x10End-of-ACIS-data");
    out
}

/// Builds a synthetic ASM binary SAB segment (`ASM BinaryFile\0 ... End-of-ASM-data`).
pub(crate) fn synthetic_asm_sab(version: u32) -> Vec<u8> {
    let mut out = b"ASM BinaryFile\0".to_vec();
    for word in [version, 0, 1, 0] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(b"\x0d\x04body\x0c\xff\xff\xff\xff\x11");
    out.extend_from_slice(b"\x0d\x0fEnd-of-ASM-data");
    out
}

/// Builds a synthetic ACIS text SAT segment.
pub(crate) fn synthetic_acis_sat(version: u32, units_per_mm: &str) -> Vec<u8> {
    format!(
        "{version} 0 1 0\n\
         16 KeyCreator 2024 12 ACIS 2024.0 24 Mon Jan 01 00:00:00 2024\n\
         {units_per_mm} 1e-06 1e-10\n\
         body $-1 -1 $-1 $-1 $-1 #\n\
         End-of-ACIS-data\n"
    )
    .into_bytes()
}

/// Encodes an OLE2 property-set section with 4-byte aligned `VT_LPSTR` / `VT_I2`
/// properties, compatible with `cadmpeg_container::property_set`.
fn encode_property_section(props: &[(u32, &str)], dict: &[(u32, &str)]) -> Vec<u8> {
    let mut entries: Vec<(u32, Vec<u8>)> = Vec::new();

    // PID_CODE_PAGE = 1 -> Windows-1252 (1252)
    let mut cp_val = Vec::new();
    cp_val.extend_from_slice(&0x0002_u16.to_le_bytes()); // VT_I2
    cp_val.extend_from_slice(&0_u16.to_le_bytes());
    cp_val.extend_from_slice(&1252_i16.to_le_bytes());
    cp_val.extend_from_slice(&0_u16.to_le_bytes());
    entries.push((1, cp_val));

    if !dict.is_empty() {
        let mut dict_val = Vec::new();
        dict_val.extend_from_slice(&u32::try_from(dict.len()).expect("count").to_le_bytes());
        for (id, name) in dict {
            let mut raw = name.as_bytes().to_vec();
            raw.push(0);
            dict_val.extend_from_slice(&id.to_le_bytes());
            dict_val.extend_from_slice(&u32::try_from(raw.len()).expect("len").to_le_bytes());
            dict_val.extend_from_slice(&raw);
        }
        while !dict_val.len().is_multiple_of(4) {
            dict_val.push(0);
        }
        entries.push((0, dict_val));
    }

    for (pid, text) in props {
        let mut val = Vec::new();
        val.extend_from_slice(&0x001e_u16.to_le_bytes()); // VT_LPSTR
        val.extend_from_slice(&0_u16.to_le_bytes());
        let mut raw = text.as_bytes().to_vec();
        raw.push(0);
        val.extend_from_slice(&u32::try_from(raw.len()).expect("len").to_le_bytes());
        val.extend_from_slice(&raw);
        while !val.len().is_multiple_of(4) {
            val.push(0);
        }
        entries.push((*pid, val));
    }

    let header_len = 8 + entries.len() * 8;
    let mut offsets = Vec::with_capacity(entries.len());
    let mut cur = header_len;
    for (_, payload) in &entries {
        offsets.push(u32::try_from(cur).expect("offset"));
        cur += payload.len();
    }

    let mut sec = Vec::with_capacity(cur);
    sec.extend_from_slice(&u32::try_from(cur).expect("size").to_le_bytes());
    sec.extend_from_slice(&u32::try_from(entries.len()).expect("count").to_le_bytes());
    for ((pid, _), off) in entries.iter().zip(&offsets) {
        sec.extend_from_slice(&pid.to_le_bytes());
        sec.extend_from_slice(&off.to_le_bytes());
    }
    for (_, payload) in entries {
        sec.extend_from_slice(&payload);
    }
    sec
}

pub(crate) fn encode_property_set_stream(sections: &[([u8; 16], Vec<u8>)]) -> Vec<u8> {
    let header_size = 28 + sections.len() * 20;
    let mut out = vec![0u8; header_size];
    put_u16(&mut out, 0, 0xfffe);
    put_u16(&mut out, 2, 0);
    put_u32(&mut out, 4, 0x0002_0006);
    put_u32(
        &mut out,
        24,
        u32::try_from(sections.len()).expect("sections"),
    );

    let mut cur = header_size;
    for (idx, (fmtid, sec_bytes)) in sections.iter().enumerate() {
        let base = 28 + idx * 20;
        out[base..base + 16].copy_from_slice(fmtid);
        put_u32(&mut out, base + 16, u32::try_from(cur).expect("offset"));
        cur += sec_bytes.len();
    }
    for (_, sec_bytes) in sections {
        out.extend_from_slice(sec_bytes);
    }
    out
}

pub(crate) fn ole_summary_info(
    title: &str,
    author: &str,
    app_name: &str,
    subject: Option<&str>,
) -> Vec<u8> {
    let mut props = vec![(2, title), (4, author), (18, app_name)];
    if let Some(subj) = subject {
        props.push((3, subj));
    }
    let sec = encode_property_section(&props, &[]);
    encode_property_set_stream(&[(SUMMARY_INFORMATION, sec)])
}

pub(crate) fn ole_doc_summary_with_units(company: &str, units: &str) -> Vec<u8> {
    let doc_sec = encode_property_section(&[(15, company)], &[]);
    let user_sec = encode_property_section(&[(2, units)], &[(2, "ModelUnits")]);
    encode_property_set_stream(&[
        (DOCUMENT_SUMMARY_INFORMATION, doc_sec),
        (USER_DEFINED_PROPERTIES, user_sec),
    ])
}

/// Specification for one root-level stream or one nested storage with child
/// streams in our synthetic CFB v3 builder.
pub(crate) enum CfbNode<'a> {
    Stream(&'a str, &'a [u8]),
    Storage(&'a str, Vec<(&'a str, &'a [u8])>),
}

fn cfb_name_key(name: &str) -> (usize, Vec<u16>) {
    let units: Vec<u16> = name.to_uppercase().encode_utf16().collect();
    (units.len(), units)
}

/// Builds a canonical CFB v3 container with regular-FAT streams (each padded
/// to at least 4096 bytes so no mini-stream is needed) and optional nested
/// storages. Siblings are sorted into MS-CFB directory-name order.
pub(crate) fn build_cfb(root_clsid: Option<[u8; 16]>, nodes: &[CfbNode<'_>]) -> Vec<u8> {
    struct DirItem {
        name: String,
        obj_type: u8,
        right: u32,
        child: u32,
        start_sector: u32,
        logical_size: u64,
        data_sectors: Vec<[u8; CFB_SECTOR]>,
    }

    let mut sorted_top: Vec<usize> = (0..nodes.len()).collect();
    sorted_top.sort_by_key(|&i| match &nodes[i] {
        CfbNode::Stream(name, _) | CfbNode::Storage(name, _) => cfb_name_key(name),
    });

    let mut items: Vec<DirItem> = vec![DirItem {
        name: "Root Entry".to_owned(),
        obj_type: 5,
        right: CFB_FREE,
        child: if nodes.is_empty() { CFB_FREE } else { 1 },
        start_sector: CFB_END,
        logical_size: 0,
        data_sectors: Vec::new(),
    }];

    let mut top_indices = Vec::new();
    for &orig_idx in &sorted_top {
        let idx = items.len();
        top_indices.push((orig_idx, idx));
        match &nodes[orig_idx] {
            CfbNode::Stream(name, data) => {
                let padded_len = data.len().max(4096).div_ceil(CFB_SECTOR) * CFB_SECTOR;
                let mut padded = data.to_vec();
                padded.resize(padded_len, 0);
                let sectors: Vec<[u8; CFB_SECTOR]> = padded
                    .chunks_exact(CFB_SECTOR)
                    .map(|c| {
                        let mut s = [0u8; CFB_SECTOR];
                        s.copy_from_slice(c);
                        s
                    })
                    .collect();
                items.push(DirItem {
                    name: (*name).to_owned(),
                    obj_type: 2,
                    right: CFB_FREE,
                    child: CFB_FREE,
                    start_sector: CFB_END,
                    logical_size: u64::try_from(padded_len).expect("size"),
                    data_sectors: sectors,
                });
            }
            CfbNode::Storage(name, _) => {
                items.push(DirItem {
                    name: (*name).to_owned(),
                    obj_type: 1,
                    right: CFB_FREE,
                    child: CFB_FREE,
                    start_sector: 0,
                    logical_size: 0,
                    data_sectors: Vec::new(),
                });
            }
        }
    }

    for pair in top_indices.windows(2) {
        items[pair[0].1].right = u32::try_from(pair[1].1).expect("dir idx");
    }

    // Add child streams under each storage, sorted into MS-CFB directory order.
    for &(orig_idx, parent_dir_idx) in &top_indices {
        let CfbNode::Storage(_, children) = &nodes[orig_idx] else {
            continue;
        };
        if children.is_empty() {
            continue;
        }
        let mut sorted_children: Vec<(&str, &[u8])> = children.clone();
        sorted_children.sort_by_key(|(name, _)| cfb_name_key(name));

        let first_child_idx = items.len();
        items[parent_dir_idx].child = u32::try_from(first_child_idx).expect("child idx");
        for (c_pos, (name, data)) in sorted_children.iter().enumerate() {
            let my_idx = items.len();
            let next_right = if c_pos + 1 < sorted_children.len() {
                u32::try_from(my_idx + 1).expect("sibling idx")
            } else {
                CFB_FREE
            };
            let padded_len = data.len().max(4096).div_ceil(CFB_SECTOR) * CFB_SECTOR;
            let mut padded = data.to_vec();
            padded.resize(padded_len, 0);
            let sectors: Vec<[u8; CFB_SECTOR]> = padded
                .chunks_exact(CFB_SECTOR)
                .map(|c| {
                    let mut s = [0u8; CFB_SECTOR];
                    s.copy_from_slice(c);
                    s
                })
                .collect();
            items.push(DirItem {
                name: (*name).to_owned(),
                obj_type: 2,
                right: next_right,
                child: CFB_FREE,
                start_sector: CFB_END,
                logical_size: u64::try_from(padded_len).expect("size"),
                data_sectors: sectors,
            });
        }
    }

    let dir_sector_count = items.len().div_ceil(4).max(1);
    let mut fat_entries: Vec<u32> = Vec::new();
    let mut sector_blobs: Vec<[u8; CFB_SECTOR]> = Vec::new();

    // Reserve directory sectors 0..dir_sector_count.
    for s in 0..dir_sector_count {
        sector_blobs.push([0u8; CFB_SECTOR]);
        if s + 1 < dir_sector_count {
            fat_entries.push(u32::try_from(s + 1).expect("dir next"));
        } else {
            fat_entries.push(CFB_END);
        }
    }

    // Allocate data sectors for every stream.
    for item in &mut items {
        if item.data_sectors.is_empty() {
            continue;
        }
        let start = u32::try_from(sector_blobs.len()).expect("start sector");
        item.start_sector = start;
        let count = item.data_sectors.len();
        for (offset, blob) in item.data_sectors.iter().enumerate() {
            let cur_sec = sector_blobs.len();
            sector_blobs.push(*blob);
            if offset + 1 < count {
                fat_entries.push(u32::try_from(cur_sec + 1).expect("next sector"));
            } else {
                fat_entries.push(CFB_END);
            }
        }
    }

    // Populate directory sectors.
    for (dir_s, chunk) in items.chunks(4).enumerate() {
        let dir_buf = &mut sector_blobs[dir_s];
        for slot in dir_buf.chunks_exact_mut(128) {
            slot[68..80].fill(0xff);
        }
        for (slot_idx, item) in chunk.iter().enumerate() {
            directory_entry(
                dir_buf,
                slot_idx,
                &item.name,
                item.obj_type,
                item.child,
                item.start_sector,
                item.logical_size,
            );
            put_u32(dir_buf, slot_idx * 128 + 72, item.right);
            if dir_s == 0 && slot_idx == 0 {
                if let Some(clsid) = root_clsid {
                    dir_buf[80..96].copy_from_slice(&clsid);
                }
            }
        }
    }

    // Add FAT sector(s) — 128 entries per 512-byte sector.
    let mut fat_sector_indices = Vec::new();
    let total_needed = fat_entries.len().div_ceil(127).max(1);
    for _ in 0..total_needed {
        let fat_sec = u32::try_from(sector_blobs.len()).expect("fat sec");
        fat_sector_indices.push(fat_sec);
        fat_entries.push(CFB_FAT);
        sector_blobs.push([0xffu8; CFB_SECTOR]);
    }
    for (f_idx, &fat_sec) in fat_sector_indices.iter().enumerate() {
        let fat_buf = &mut sector_blobs[usize::try_from(fat_sec).expect("fat idx")];
        fat_buf.fill(0xff);
        let start_entry = f_idx * 128;
        for slot in 0..128 {
            if let Some(&val) = fat_entries.get(start_entry + slot) {
                put_u32(fat_buf, slot * 4, val);
            }
        }
    }

    let mut out = vec![0u8; CFB_SECTOR * (1 + sector_blobs.len())];
    out[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut out, 24, 0x003e);
    put_u16(&mut out, 26, 3);
    put_u16(&mut out, 28, 0xfffe);
    put_u16(&mut out, 30, 9);
    put_u16(&mut out, 32, 6);
    put_u32(
        &mut out,
        44,
        u32::try_from(fat_sector_indices.len()).expect("fat count"),
    );
    put_u32(&mut out, 48, 0);
    put_u32(&mut out, 56, 4096);
    put_u32(&mut out, 60, CFB_END);
    put_u32(&mut out, 68, CFB_END);
    for idx in 0..109 {
        put_u32(&mut out, 76 + idx * 4, CFB_FREE);
    }
    for (idx, &fat_sec) in fat_sector_indices.iter().enumerate() {
        put_u32(&mut out, 76 + idx * 4, fat_sec);
    }
    for (idx, blob) in sector_blobs.iter().enumerate() {
        let start = (idx + 1) * CFB_SECTOR;
        out[start..start + CFB_SECTOR].copy_from_slice(blob);
    }
    out
}

/// Canonical `KeyCreator` OLE2 CFBF `.ckd` fixture with nested `KeyCreator`
/// storage, `PartData`, `ACIS` (embedded SAB + SAT), `LevelTable`,
/// `LayoutData`, `NotesData`, `\x05SummaryInformation`, and
/// `\x05DocumentSummaryInformation`.
pub(crate) fn synthetic_keycreator_cfb() -> Vec<u8> {
    let summary = ole_summary_info(
        "Hydraulic Manifold Block",
        "KeyCreator Designer",
        "Kubotek KeyCreator 2024.1",
        Some("Machined 6061-T6 Manifold"),
    );
    let doc_summary = ole_doc_summary_with_units("Kubotek Example Works", "Millimeters");
    let part_data = b"EntityTable\0LevelTable\0LayoutData\0NotesData\0Revision=C\0";
    let mut acis_stream = b"KCACIS\0\0".to_vec();
    acis_stream.extend_from_slice(&synthetic_acis_sab(21_800));
    acis_stream.extend_from_slice(b"\0\0");
    acis_stream.extend_from_slice(&synthetic_acis_sat(700, "1"));

    build_cfb(
        None,
        &[
            CfbNode::Storage(
                "KeyCreator",
                vec![
                    ("PartData", part_data),
                    ("ACIS", &acis_stream),
                    ("LevelTable", b"Levels\0Level1=Solids\0"),
                    ("LayoutData", b"DrawingLayout\0Sheet1\0"),
                    ("NotesData", b"DraftingNote\0Break all sharp edges\0"),
                ],
            ),
            CfbNode::Stream("\u{5}SummaryInformation", &summary),
            CfbNode::Stream("\u{5}DocumentSummaryInformation", &doc_summary),
        ],
    )
}

/// Tier-2 `KeyCreator` CFBF `.ckd` fixture carrying `ModelData` + `ACIS` streams
/// corroborated by `\x05SummaryInformation` (`CreatingApplication = "CADKEY 19.0"`).
pub(crate) fn synthetic_cadkey_tier2_cfb() -> Vec<u8> {
    let summary = ole_summary_info("Flange Plate", "CADKEY User", "CADKEY 19.0", None);
    let sat = synthetic_acis_sat(700, "25.4");
    build_cfb(
        None,
        &[
            CfbNode::Stream("ModelData", b"EntityTable\0Wireframe\0"),
            CfbNode::Stream("ACIS", &sat),
            CfbNode::Stream("\u{5}SummaryInformation", &summary),
        ],
    )
}

/// Native binary `.ckd` fixture opening with `KeyCreator CKD V2024\n` and
/// carrying metadata + an embedded ASM SAB and text SAT segment.
pub(crate) fn synthetic_binary_keycreator_ckd() -> Vec<u8> {
    let mut out = b"KeyCreator CKD V2024.0\n".to_vec();
    out.extend_from_slice(b"Title=Gearbox Cover\0Author=M. Engineer\0Units=in\0");
    out.extend_from_slice(b"EntityTable\0LevelTable\0LayoutData\0NotesData\0");
    out.extend_from_slice(&synthetic_asm_sab(22_400));
    out.extend_from_slice(b"\0\0");
    out.extend_from_slice(&synthetic_acis_sat(700, "25.4"));
    out
}

/// Native NUL-framed CADKEY binary `.ckd` fixture (`CADKEY\0CKD\019.0\0...`).
pub(crate) fn synthetic_binary_cadkey_nul_ckd() -> Vec<u8> {
    let mut out = b"CADKEY\0CKD\x0019.0\0".to_vec();
    out.extend_from_slice(b"Title=Legacy Bracket\0Units=mm\0EntityTable\0");
    out.extend_from_slice(&synthetic_acis_sab(700));
    out
}

/// Native `CKD\0KeyCreator...` binary fixture.
pub(crate) fn synthetic_ckd_nul_prefix() -> Vec<u8> {
    let mut out = b"CKD\0KeyCreator 2023.1\0".to_vec();
    out.extend_from_slice(b"Title=Spindle Shaft\0EntityTable\0");
    out.extend_from_slice(&synthetic_acis_sat(700, "1"));
    out
}

/// Foreign OLE2 fixtures that `CkdCodec` MUST strictly reject.
pub(crate) fn foreign_solidworks_cfb() -> Vec<u8> {
    let mut cfb = compound_fixture();
    let dir = &mut cfb[512..1024];
    directory_entry(dir, 1, "SwXmlContents", 2, CFB_FREE, 1, 4096);
    cfb
}

pub(crate) fn foreign_inventor_cfb() -> Vec<u8> {
    let mut cfb = compound_fixture();
    let dir = &mut cfb[512..1024];
    directory_entry(dir, 1, "RSeStorage", 2, CFB_FREE, 1, 4096);
    cfb
}

pub(crate) fn foreign_alibre_cfb() -> Vec<u8> {
    build_cfb(
        None,
        &[
            CfbNode::Stream("SAB_DATA", &synthetic_acis_sab(21_800)),
            CfbNode::Stream("STEP_DATA", b"ISO-10303-21;ALIBRE_SCHEMA;"),
        ],
    )
}

pub(crate) fn foreign_ironcad_cfb() -> Vec<u8> {
    // IronCAD scene root CLSID {0002c52b-0000-0000-c000-000000000046}
    let clsid = [
        0x2b, 0xc5, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ];
    build_cfb(
        Some(clsid),
        &[
            CfbNode::Stream("Shape Data", b"ironcad"),
            CfbNode::Stream("Document Data", b"ironcad"),
            CfbNode::Stream("Brep Data", &synthetic_acis_sab(21_800)),
        ],
    )
}

pub(crate) fn foreign_solidedge_cfb() -> Vec<u8> {
    build_cfb(
        None,
        &[
            CfbNode::Stream("JSitesList", b"se"),
            CfbNode::Stream("PSMroots", b"se"),
        ],
    )
}

pub(crate) fn foreign_revit_cfb() -> Vec<u8> {
    build_cfb(
        None,
        &[
            CfbNode::Stream("BasicFileInfo", b"revit"),
            CfbNode::Stream("RevitPreview4.0", b"preview"),
        ],
    )
}

pub(crate) fn foreign_nwd_cfb() -> Vec<u8> {
    build_cfb(
        None,
        &[CfbNode::Stream("NwdDocument", b"#LcUStream-V1.1\n")],
    )
}

pub(crate) fn foreign_dgn_v8_cfb() -> Vec<u8> {
    build_cfb(
        None,
        &[
            CfbNode::Stream("Dgn~H", b"dgn"),
            CfbNode::Stream("Dgn~Mf", b"dgn"),
        ],
    )
}

pub(crate) fn foreign_office_word_cfb() -> Vec<u8> {
    let summary = ole_summary_info("CADKEY Notes", "Office User", "Microsoft Word", None);
    build_cfb(
        None,
        &[
            CfbNode::Stream("WordDocument", b"word"),
            CfbNode::Stream("\u{5}SummaryInformation", &summary),
        ],
    )
}

pub(crate) fn foreign_uncorroborated_partdata_cfb() -> Vec<u8> {
    let summary = ole_summary_info("Generic Part", "Someone", "OtherCAD 1.0", None);
    build_cfb(
        None,
        &[
            CfbNode::Stream("PartData", b"generic"),
            CfbNode::Stream("ACIS", &synthetic_acis_sab(700)),
            CfbNode::Stream("\u{5}SummaryInformation", &summary),
        ],
    )
}
