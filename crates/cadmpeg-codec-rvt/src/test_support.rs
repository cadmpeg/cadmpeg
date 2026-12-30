// SPDX-License-Identifier: Apache-2.0
//! Synthetic Autodesk Revit compound-file builders for unit and integration tests.

use std::fmt::Write as _;
use std::io::{Cursor, Write};

use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::compound::directory_entry;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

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

/// Builds a canonical CFB v3 container from a tree of storages and streams.
pub(crate) fn build_cfb(root_children: &[CfbNode<'_>]) -> Vec<u8> {
    build_cfb_with_options(root_children, false)
}

/// Builds a CFB v3 container whose first stream chain is unterminated (lacks
/// `ENDOFCHAIN` after its required sectors), exercising `ContainerNoncanonical`.
pub(crate) fn build_cfb_noncanonical_chain(root_children: &[CfbNode<'_>]) -> Vec<u8> {
    build_cfb_with_options(root_children, true)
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
    // MS-CFB orders sibling entries by UTF-16 length first, then uppercase UTF-16 code units.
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
    // Chain as right-leaning binary tree (valid CFB directory tree).
    for pair in ids.windows(2) {
        entries[usize::try_from(pair[0]).unwrap()].right = pair[1];
    }
    ids[0]
}

fn build_cfb_with_options(
    root_children: &[CfbNode<'_>],
    unterminated_first_big_stream: bool,
) -> Vec<u8> {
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
    let mut damaged_one = false;

    let alloc_regular = |data: &[u8],
                         sectors: &mut Vec<[u8; CFB_SECTOR]>,
                         fat: &mut Vec<u32>,
                         damage: bool|
     -> u32 {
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
            let next = if i + 1 < count {
                idx + 1
            } else if damage {
                CFB_FREE
            } else {
                CFB_END
            };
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
            let damage = unterminated_first_big_stream && !damaged_one;
            if damage {
                damaged_one = true;
            }
            alloc_regular(bytes, &mut sectors, &mut fat, damage)
        }
    };

    entries[0].child = insert_siblings(root_children, &mut entries, &mut alloc_stream);

    // Write mini-stream into regular sectors.
    if !mini_data.is_empty() {
        entries[0].start = alloc_regular(&mini_data, &mut sectors, &mut fat, false);
        entries[0].size = u64::try_from(mini_data.len()).unwrap();
    }

    // Write mini-FAT into regular sectors.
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
        let start = alloc_regular(&mf_bytes, &mut sectors, &mut fat, false);
        (start, count)
    };

    // Write directory sectors (4 entries per 512-byte sector).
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
    let dir_start = alloc_regular(&dir_bytes, &mut sectors, &mut fat, false);

    // Reserve FAT sector(s) and mark their slots with CFB_FAT.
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

    // Assemble header + sectors.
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

fn push_len_utf16(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

fn push_utf16_line(out: &mut Vec<u8>, text: &str) {
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(b"\r\x00\n\x00");
}

pub(crate) fn build_basic_file_info_v10(
    revit_build: &str,
    last_save_path: &str,
    locale: &str,
    doc_guid: &str,
    doc_inc: &str,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&10_u32.to_le_bytes());
    out.push(0); // workshared
    out.push(0); // central flag
    push_len_utf16(&mut out, "");
    push_len_utf16(&mut out, "");
    push_len_utf16(&mut out, revit_build);
    push_len_utf16(&mut out, last_save_path);
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.push(0);
    push_len_utf16(&mut out, "00000000-0000-0000-0000-000000000000");
    push_len_utf16(&mut out, locale);
    out.push(0);
    out.extend_from_slice(&doc_inc.parse::<u32>().unwrap_or(1).to_le_bytes());
    push_len_utf16(&mut out, doc_guid);
    push_len_utf16(&mut out, doc_guid);
    push_len_utf16(&mut out, doc_inc);
    push_len_utf16(&mut out, "00000000-0000-0000-0000-000000000000");
    out.extend_from_slice(b"\r\n");

    push_utf16_line(&mut out, "Worksharing: Not enabled");
    push_utf16_line(&mut out, &format!("Revit Build: {revit_build}"));
    push_utf16_line(&mut out, &format!("Last Save Path: {last_save_path}"));
    push_utf16_line(&mut out, &format!("Locale when saved: {locale}"));
    push_utf16_line(&mut out, &format!("Unique Document GUID: {doc_guid}"));
    push_utf16_line(&mut out, &format!("Unique Document Increments: {doc_inc}"));
    out.extend_from_slice(b"\r\n");
    out
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_basic_file_info_v14(
    format_year: &str,
    build: &str,
    last_save_path: &str,
    locale: &str,
    doc_guid: &str,
    doc_inc: &str,
    author: &str,
    client_app: &str,
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&14_u32.to_le_bytes());
    out.push(0);
    out.push(0);
    push_len_utf16(&mut out, "");
    push_len_utf16(&mut out, "");
    push_len_utf16(&mut out, format_year);
    push_len_utf16(&mut out, build);
    push_len_utf16(&mut out, last_save_path);
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.push(0);
    push_len_utf16(&mut out, "00000000-0000-0000-0000-000000000000");
    push_len_utf16(&mut out, locale);
    out.push(0);
    out.extend_from_slice(&doc_inc.parse::<u32>().unwrap_or(1).to_le_bytes());
    push_len_utf16(&mut out, doc_guid);
    push_len_utf16(&mut out, doc_guid);
    push_len_utf16(&mut out, doc_inc);
    push_len_utf16(&mut out, "00000000-0000-0000-0000-000000000000");
    out.push(0); // IsSingleUserCloudModel
    push_len_utf16(&mut out, author);
    push_len_utf16(&mut out, client_app);
    out.extend_from_slice(b"\r\n");

    push_utf16_line(&mut out, "Worksharing: Not enabled");
    push_utf16_line(&mut out, &format!("Format: {format_year}"));
    push_utf16_line(&mut out, &format!("Build: {build}"));
    push_utf16_line(&mut out, &format!("Last Save Path: {last_save_path}"));
    push_utf16_line(&mut out, &format!("Locale when saved: {locale}"));
    // Reproduce the Revit ASCII-value quirk on IsSingleUserCloudModel.
    for unit in "IsSingleUserCloudModel: ".encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(b"False\x00\r\x00\n\x00");
    push_utf16_line(&mut out, &format!("Author: {author}"));
    push_utf16_line(&mut out, &format!("ClientAppName: {client_app}"));
    out.extend_from_slice(b"\r\n");
    out
}

pub(crate) fn build_part_atom_xml(
    title: &str,
    category: &str,
    version: &str,
    variations: Option<u32>,
) -> Vec<u8> {
    let family_block = match variations {
        Some(count) => format!(
            "<A:family type=\"user\"><A:variationCount>{count}</A:variationCount></A:family>"
        ),
        None => String::new(),
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\
         <entry xmlns=\"http://www.w3.org/2005/Atom\" xmlns:A=\"urn:schemas-autodesk-com:partatom\">\
         <title>{title}</title>\
         <updated>2023-01-15T12:00:00Z</updated>\
         <category><term>{category}</term><scheme>adsk:revit:grouping</scheme></category>\
         <link rel=\"design-2d\" type=\"application/rfa\" href=\".\">\
         <A:design-file><A:product>Revit</A:product><A:product-version>{version}</A:product-version></A:design-file>\
         </link>{family_block}</entry>"
    )
    .into_bytes()
}

pub(crate) fn build_project_information_zip(
    title: &str,
    version: &str,
    project_name: &str,
    project_number: &str,
) -> Vec<u8> {
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\
         <entry xmlns=\"http://www.w3.org/2005/Atom\" xmlns:A=\"urn:schemas-autodesk-com:partatom\">\
         <title>{title}</title>\
         <updated>2023-02-20T08:30:00Z</updated>\
         <link rel=\"design-2d\" type=\"application/rvt\" href=\".\">\
         <A:design-file><A:product>Revit</A:product><A:product-version>{version}</A:product-version></A:design-file>\
         </link>\
         <A:features><A:feature><A:title>Project Information</A:title>\
         <A:group><A:title>Other</A:title>\
         <Project_Name>{project_name}</Project_Name>\
         <Project_Number>{project_number}</Project_Number>\
         </A:group></A:feature></A:features></entry>"
    );
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        writer.start_file("project.xml", options).unwrap();
        writer.write_all(xml.as_bytes()).unwrap();
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

pub(crate) fn build_transmission_data(
    version: &str,
    is_transmitted: bool,
    refs: &[(&str, &str, &str, &str)],
) -> Vec<u8> {
    let mut xml = format!(
        "<?xml version=\"1.0\"?>\r\n<TransmissionData isTransmitted=\"{is_transmitted}\" userData=\"\" version=\"{version}\">"
    );
    for (id, kind, path, state) in refs {
        write!(
            xml,
            "<ExternalFileReference>\
             <ElementId>{id}</ElementId>\
             <ExternalFileReferenceType>{kind}</ExternalFileReferenceType>\
             <LastSavedPath>{path}</LastSavedPath>\
             <LastSavedLoadState>{state}</LastSavedLoadState>\
             </ExternalFileReference>"
        )
        .unwrap();
    }
    xml.push_str("</TransmissionData>");
    let units: Vec<u16> = xml.encode_utf16().collect();
    let mut out = Vec::with_capacity(4 + units.len() * 2);
    out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

pub(crate) fn minimal_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']);
    // IHDR chunk (13 bytes).
    out.extend_from_slice(&13_u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 2, 0, 0, 0]);
    out.extend_from_slice(&0_u32.to_be_bytes()); // CRC placeholder
                                                 // IEND chunk (0 bytes).
    out.extend_from_slice(&0_u32.to_be_bytes());
    out.extend_from_slice(b"IEND");
    out.extend_from_slice(&0xae42_6082_u32.to_be_bytes());
    out
}

pub(crate) fn build_revit_preview_stream(png: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&0x0522_1962_u32.to_le_bytes());
    out.extend_from_slice(b"FilePreview\0ARasterImage\0m_compressedImage\0");
    out.extend_from_slice(&u32::try_from(png.len()).unwrap().to_le_bytes());
    out.extend_from_slice(png);
    out.extend_from_slice(&72.0_f64.to_le_bytes());
    out.extend_from_slice(&72.0_f64.to_le_bytes());
    out.extend_from_slice(&128_u32.to_le_bytes());
    out.extend_from_slice(&128_u32.to_le_bytes());
    out
}

pub(crate) fn synthetic_project_rvt() -> Vec<u8> {
    let bfi = build_basic_file_info_v14(
        "2023",
        "20220503_1030(x64)",
        "sample.rvt",
        "ENU",
        "5062665a-0adc-4989-9c79-ce906cd5b5d7",
        "3",
        "Autodesk Revit",
        "RevitApplication",
    );
    let proj_info =
        build_project_information_zip("Sample Building", "2023", "Sample Project", "101");
    let transmission = build_transmission_data(
        "5",
        false,
        &[("100", "Keynote Table", "keynotes.txt", "Loaded")],
    );
    let preview = build_revit_preview_stream(&minimal_png(128, 128));
    let global_latest = vec![0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    let partition_0 = vec![0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x02];
    let formats_latest = vec![0x1f, 0x8b, 0x08, 0x00];

    build_cfb(&[
        CfbNode::storage("Global", vec![CfbNode::stream("Latest", &global_latest)]),
        CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats_latest)]),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &partition_0)]),
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::stream("TransmissionData", &transmission),
        CfbNode::stream("ProjectInformation", &proj_info),
    ])
}

pub(crate) fn synthetic_family_rfa() -> Vec<u8> {
    let bfi = build_basic_file_info_v10(
        "Autodesk Revit 2018 (Build: 20180329_1100(x64))",
        "fixture.rfa",
        "ENU",
        "dddf3e0e-b92e-4c55-8121-a336004c953a",
        "5",
    );
    let part_atom = build_part_atom_xml("Fixture", "Furniture", "2018", Some(2));
    let transmission = build_transmission_data("5", false, &[]);
    let preview = build_revit_preview_stream(&minimal_png(64, 64));
    let global_latest = vec![0x05, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    let partition_0 = vec![0x09, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];

    build_cfb(&[
        CfbNode::storage("Global", vec![CfbNode::stream("Latest", &global_latest)]),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &partition_0)]),
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::stream("TransmissionData", &transmission),
        CfbNode::stream("PartAtom", &part_atom),
    ])
}
