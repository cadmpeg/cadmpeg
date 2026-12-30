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

pub(crate) fn push_len_utf16(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

pub(crate) fn push_utf16_line(out: &mut Vec<u8>, text: &str) {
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

#[derive(Clone, Copy)]
pub(crate) struct BasicFileInfoV14<'a> {
    pub(crate) format_year: &'a str,
    pub(crate) build: &'a str,
    pub(crate) last_save_path: &'a str,
    pub(crate) locale: &'a str,
    pub(crate) doc_guid: &'a str,
    pub(crate) doc_inc: &'a str,
    pub(crate) author: &'a str,
    pub(crate) client_app: &'a str,
}

pub(crate) fn build_basic_file_info_v14(fields: BasicFileInfoV14<'_>) -> Vec<u8> {
    let BasicFileInfoV14 {
        format_year,
        build,
        last_save_path,
        locale,
        doc_guid,
        doc_inc,
        author,
        client_app,
    } = fields;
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
    let bfi = build_basic_file_info_v14(BasicFileInfoV14 {
        format_year: "2023",
        build: "20220503_1030(x64)",
        last_save_path: "project.rvt",
        locale: "ENU",
        doc_guid: "5062665a-0adc-4989-9c79-ce906cd5b5d7",
        doc_inc: "3",
        author: "Autodesk Revit",
        client_app: "RevitApplication",
    });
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

/// Wraps `payload` in a single RFC 1952 gzip member.
pub(crate) fn gzip_encode(payload: &[u8]) -> Vec<u8> {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(payload).expect("gzip write");
    enc.finish().expect("gzip finish")
}

/// Inserts 353-byte page interstitials after every 64,896 payload bytes.
pub(crate) fn insert_page_gaps(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for chunk in bytes.chunks(crate::pages::PAGE_DATA_LEN) {
        out.extend_from_slice(chunk);
        if chunk.len() == crate::pages::PAGE_DATA_LEN {
            out.resize(out.len() + crate::pages::PAGE_GAP_LEN, 0xcd);
        }
    }
    out
}

/// Encodes a length-prefixed UTF-16LE string (`u32` code-unit count + units).
pub(crate) fn encode_u16str(text: &str) -> Vec<u8> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut out = Vec::with_capacity(4 + units.len() * 2);
    out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for u in units {
        out.extend_from_slice(&u.to_le_bytes());
    }
    out
}

/// Builder for a synthetic `Formats/Latest` binary class schema.
pub(crate) struct SchemaBuilder {
    buf: Vec<u8>,
    next_tag: u16,
    guid_lists: bool,
}

impl SchemaBuilder {
    pub(crate) fn new(guid_lists: bool) -> Self {
        Self {
            buf: Vec::new(),
            next_tag: crate::schema::FIRST_CLASS_TAG,
            guid_lists,
        }
    }

    /// Appends a top-level class definition and returns its assigned tag.
    pub(crate) fn add_class(
        &mut self,
        name: &str,
        parent_tag: u16,
        fields: &[(&str, u32, Option<u16>)],
    ) -> u16 {
        let tag = self.next_tag;
        self.next_tag += 1;
        self.buf.extend_from_slice(&0_u16.to_le_bytes());
        self.buf
            .extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        self.buf.extend_from_slice(name.as_bytes());
        self.buf.extend_from_slice(&parent_tag.to_le_bytes());
        self.buf.extend_from_slice(&1_u32.to_le_bytes());
        self.buf
            .extend_from_slice(&u32::try_from(fields.len()).unwrap().to_le_bytes());
        for &(fname, desc, ref_tag) in fields {
            self.buf
                .extend_from_slice(&u32::try_from(fname.len()).unwrap().to_le_bytes());
            self.buf.extend_from_slice(fname.as_bytes());
            self.buf.extend_from_slice(&desc.to_le_bytes());
            if let Some(rt) = ref_tag {
                self.buf.extend_from_slice(&rt.to_le_bytes());
            }
        }
        if self.guid_lists {
            self.buf.extend_from_slice(&0_u32.to_le_bytes());
        }
        tag
    }

    /// Appends a class with a fixed-size array field (`modifier = 0x10`) for
    /// building `XYZ` and similar geometry structs.
    pub(crate) fn add_class_fixed_array(
        &mut self,
        name: &str,
        parent_tag: u16,
        field_name: &str,
        base: u8,
        array_len: u32,
    ) -> u16 {
        let tag = self.next_tag;
        self.next_tag += 1;
        self.buf.extend_from_slice(&0_u16.to_le_bytes());
        self.buf
            .extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        self.buf.extend_from_slice(name.as_bytes());
        self.buf.extend_from_slice(&parent_tag.to_le_bytes());
        self.buf.extend_from_slice(&1_u32.to_le_bytes());
        self.buf.extend_from_slice(&1_u32.to_le_bytes());
        self.buf
            .extend_from_slice(&u32::try_from(field_name.len()).unwrap().to_le_bytes());
        self.buf.extend_from_slice(field_name.as_bytes());
        let desc = u32::from(base) | (0x10_u32 << 8);
        self.buf.extend_from_slice(&desc.to_le_bytes());
        self.buf.extend_from_slice(&array_len.to_le_bytes());
        if self.guid_lists {
            self.buf.extend_from_slice(&0_u32.to_le_bytes());
        }
        tag
    }

    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.buf.extend_from_slice(&[0_u8; 8]);
        self.buf
    }
}

pub(crate) fn desc(base: u8, modifier: u8) -> u32 {
    u32::from(base) | (u32::from(modifier) << 8)
}

type SyntheticTables = (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>);

fn build_synthetic_schema_and_tables(
    release: u32,
    is_family: bool,
    embedded_key: Option<[u8; 16]>,
) -> SyntheticTables {
    let id64 = release >= 2024;
    let mut sb = SchemaBuilder::new(true);

    let id_inner = if id64 {
        sb.add_class("ElemId64Inner", 0, &[("m_id64", desc(11, 0), None)])
    } else {
        sb.add_class("ElemId32Inner", 0, &[("m_id", desc(4, 0), None)])
    };
    let elem_id = sb.add_class("ElementId", 0, &[("m_id", desc(14, 0), Some(id_inner))]);
    let xyz = sb.add_class_fixed_array("XYZ", 0, "m_xyz", 7, 3);
    let plane_surf = sb.add_class("Plane", 0, &[("m_origin", desc(14, 0), Some(xyz))]);
    let elem_base = sb.add_class(
        "Element",
        0,
        &[
            ("m_id", desc(14, 0), Some(elem_id)),
            ("m_assocLevelId", desc(14, 0), Some(elem_id)),
            ("m_famId", desc(14, 0), Some(elem_id)),
            ("m_createdPhaseId", desc(14, 0), Some(elem_id)),
            ("m_demolishedPhaseId", desc(14, 0), Some(elem_id)),
            ("m_designOptionId", desc(14, 0), Some(elem_id)),
        ],
    );
    let level = sb.add_class(
        "Level",
        elem_base,
        &[
            ("m_text", desc(8, 0x60), None),
            ("m_isBuildingStory", desc(1, 0), None),
            ("m_pSurface", desc(14, 1), None),
        ],
    );
    let family = sb.add_class(
        "Family",
        elem_base,
        &[
            ("m_name", desc(8, 0x60), None),
            ("m_categoryId", desc(14, 0), Some(elem_id)),
            ("m_contentKey", desc(9, 0), None),
        ],
    );
    let family_symbol = sb.add_class(
        "FamilySymbol",
        elem_base,
        &[
            ("m_name", desc(8, 0x60), None),
            ("m_categoryId", desc(14, 0), Some(elem_id)),
        ],
    );
    let mat_inner = sb.add_class(
        "Material",
        0,
        &[
            ("m_name", desc(8, 0x60), None),
            ("m_color", desc(5, 0), None),
        ],
    );
    let material_elem = sb.add_class(
        "MaterialElem",
        elem_base,
        &[("m_pMaterial", desc(14, 1), None)],
    );
    let content_marker = sb.add_class("ContentMarker", 0, &[]);
    let content_key = sb.add_class("ContentKey", 0, &[]);
    let segment_marker = sb.add_class("SegmentMarker", 0, &[]);
    let segment_checkback = sb.add_class("SegmentCheckback", 0, &[]);

    let guid_wrap = sb.add_class("GuidWrap", 0, &[("m_guid", desc(9, 0), None)]);
    sb.add_class(
        "Episode",
        0,
        &[
            ("m_eGUID", desc(14, 0), Some(guid_wrap)),
            ("m_strength", desc(2, 0), None),
        ],
    );
    let episode_list = sb.add_class("EpisodeList", 0, &[("m_oEpisodes", desc(14, 0x51), None)]);
    let history = sb.add_class(
        "DocumentHistory",
        0,
        &[
            ("m_episodeList", desc(14, 0), Some(episode_list)),
            ("m_hdrA", desc(4, 0), None),
            ("m_hdrB", desc(4, 0), None),
            ("m_hdrEpisodeCount", desc(4, 0), None),
            ("m_hdrC", desc(4, 0), None),
            ("m_creationGUID", desc(14, 0), Some(guid_wrap)),
            ("m_detachGUID", desc(14, 0), Some(guid_wrap)),
            ("m_upgradeGUID", desc(14, 0), Some(guid_wrap)),
            ("m_previousUpgradeGUID", desc(14, 0), Some(guid_wrap)),
            ("m_saveAsGUID", desc(14, 0), Some(guid_wrap)),
            ("m_upgradeVersions", desc(4, 0x50), None),
        ],
    );

    let elem_hist = sb.add_class(
        "ElemHistory",
        0,
        &[
            ("m_originalElementId", desc(14, 0), Some(elem_id)),
            ("m_creationDate", desc(14, 0), Some(elem_id)),
            ("m_lastModificationDate", desc(14, 0), Some(elem_id)),
            ("m_lastUserModificationDate", desc(14, 0), Some(elem_id)),
        ],
    );
    let part_id = sb.add_class("PartitionId", 0, &[("m_id", desc(4, 0), None)]);
    let elem_rec = sb.add_class(
        "ElemRec",
        0,
        &[
            ("m_id", desc(14, 0), Some(elem_id)),
            ("m_history", desc(14, 0), Some(elem_hist)),
            ("m_OwningElementId", desc(14, 0), Some(elem_id)),
            ("m_partitionId", desc(14, 0), Some(part_id)),
        ],
    );
    let elem_table = sb.add_class(
        "ElemTable",
        0,
        &[("m_elemArr", desc(14, 0x50), Some(elem_rec))],
    );

    let inc_ver = sb.add_class(
        "IncVersion",
        0,
        &[
            ("m_causedByIncrementNumber", desc(4, 0), None),
            ("m_totalElements", desc(5, 0), None),
        ],
    );
    let ep_id = sb.add_class("EpisodeId", 0, &[("m_id", desc(4, 0), None)]);
    let inc_row = sb.add_class(
        "IncRow",
        0,
        &[
            ("m_greatest", desc(14, 0), Some(ep_id)),
            ("m_totalEpisodes", desc(5, 0), None),
            ("m_totalElements", desc(5, 0), None),
            ("m_incrementVersions", desc(14, 0x50), Some(inc_ver)),
        ],
    );
    let inc_table = sb.add_class(
        "DocumentIncrementTable",
        0,
        &[
            ("m_increments", desc(14, 0x50), Some(inc_row)),
            ("m_localIncrements", desc(14, 0x50), Some(inc_row)),
        ],
    );

    let schema_raw = sb.finish();
    let formats_stream = insert_page_gaps(&gzip_encode(&schema_raw));

    // Helper closures for element ids.
    let push_id = |out: &mut Vec<u8>, v: i64| {
        if id64 {
            out.extend_from_slice(&v.to_le_bytes());
        } else {
            out.extend_from_slice(&i32::try_from(v).unwrap_or(0).to_le_bytes());
        }
    };

    // Global/History with 1 episode matching both header offsets and schema fields.
    let proj_guid = [1_u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
    let mut hist = Vec::new();
    hist.extend_from_slice(&history.to_le_bytes()); // 0..2
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 2..6 empty m_oEpisodes
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 6..10 m_hdrA
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 10..14 m_hdrB
    hist.extend_from_slice(&1_u32.to_le_bytes()); // 14..18 (0x0e) header episode count
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 18..22 m_hdrC
    for _ in 0..5 {
        hist.extend_from_slice(&proj_guid); // 0x16, 0x26, 0x36, 0x46, 0x56
    }
    hist.extend_from_slice(&0_u32.to_le_bytes()); // 0x66..0x6a m_upgradeVersions count
    hist.extend_from_slice(&1_u32.to_le_bytes()); // 0x6a..0x6e 1 counted episode
    hist.extend_from_slice(&proj_guid); // m_eGUID
    hist.push(0x1e); // m_strength / entry terminator
    hist.extend_from_slice(&[0_u8; 4]);
    let mut history_stream = vec![0_u8; 8];
    history_stream.extend_from_slice(&gzip_encode(&hist));

    // Global/ElemTable with 4 elements: 10 (Level), 20 (Family), 21 (FamilySymbol), 30 (MaterialElem).
    let ids = [10_i64, 20, 21, 30];
    let mut et = Vec::new();
    et.extend_from_slice(&elem_table.to_le_bytes());
    et.extend_from_slice(&u32::try_from(ids.len()).unwrap().to_le_bytes());
    for &id in &ids {
        push_id(&mut et, id); // m_id
        push_id(&mut et, id); // m_originalElementId
        push_id(&mut et, 0); // m_creationDate
        push_id(&mut et, 0); // m_lastModificationDate
        push_id(&mut et, 0); // m_lastUserModificationDate
        push_id(&mut et, -1); // m_OwningElementId
        et.extend_from_slice(&0_i32.to_le_bytes()); // m_partitionId
    }
    et.extend_from_slice(&0_u32.to_le_bytes()); // 0 graveyard rows
    let mut elem_table_stream = vec![0_u8; 8];
    elem_table_stream.extend_from_slice(&gzip_encode(&et));

    // Global/DocumentIncrementTable (1 row covering episode 0, 4 elements).
    let mut inc = Vec::new();
    inc.extend_from_slice(&inc_table.to_le_bytes());
    for _ in 0..2 {
        inc.extend_from_slice(&1_u32.to_le_bytes()); // 1 row
        inc.extend_from_slice(&0_i32.to_le_bytes()); // m_greatest (EpisodeId)
        inc.extend_from_slice(&1_u32.to_le_bytes()); // m_totalEpisodes
        inc.extend_from_slice(&4_u32.to_le_bytes()); // m_totalElements
        inc.extend_from_slice(&1_u32.to_le_bytes()); // 1 version
        inc.extend_from_slice(&(-1_i32).to_le_bytes());
        inc.extend_from_slice(&4_u32.to_le_bytes());
    }
    inc.extend_from_slice(&[0_u8; 4]);
    let mut inc_stream = vec![0_u8; 8];
    inc_stream.extend_from_slice(&gzip_encode(&inc));

    let push_elem_base = |out: &mut Vec<u8>, id: i64, level_id: i64, fam_id: i64| {
        push_id(out, id);
        push_id(out, level_id);
        push_id(out, fam_id);
        push_id(out, -1); // created phase
        push_id(out, -1); // demolished phase
        push_id(out, -1); // design option
    };

    // Build Level (10), Family (20), FamilySymbol (21), MaterialElem (30).
    let mut level_body = Vec::new();
    level_body.extend_from_slice(&level.to_le_bytes());
    push_elem_base(&mut level_body, 10, -1, -1);
    level_body.extend_from_slice(&encode_u16str("Level 1"));
    level_body.push(1); // isBuildingStory = true
    level_body.extend_from_slice(&1_u32.to_le_bytes()); // ptr token 1 -> Plane
    level_body.extend_from_slice(&plane_surf.to_le_bytes());
    level_body.extend_from_slice(&0.0_f64.to_le_bytes());
    level_body.extend_from_slice(&0.0_f64.to_le_bytes());
    level_body.extend_from_slice(&10.0_f64.to_le_bytes()); // 10 ft = 3048 mm

    let mut fam_body = Vec::new();
    fam_body.extend_from_slice(&family.to_le_bytes());
    push_elem_base(&mut fam_body, 20, -1, -1);
    fam_body.extend_from_slice(&encode_u16str("DoorFamily"));
    push_id(&mut fam_body, -2_000_023);
    fam_body.extend_from_slice(&embedded_key.unwrap_or([0_u8; 16]));

    let mut sym_body = Vec::new();
    sym_body.extend_from_slice(&family_symbol.to_le_bytes());
    push_elem_base(&mut sym_body, 21, -1, 20);
    sym_body.extend_from_slice(&encode_u16str("900x2100"));
    push_id(&mut sym_body, -2_000_023);

    let mut mat_body = Vec::new();
    mat_body.extend_from_slice(&material_elem.to_le_bytes());
    push_elem_base(&mut mat_body, 30, -1, -1);
    mat_body.extend_from_slice(&2_u32.to_le_bytes()); // ptr token 2 -> Material
    mat_body.extend_from_slice(&mat_inner.to_le_bytes());
    mat_body.extend_from_slice(&encode_u16str("Concrete"));
    mat_body.extend_from_slice(&0x0080_6040_u32.to_le_bytes()); // RGB (0x40, 0x60, 0x80)

    let mut group_buf = Vec::new();
    let mut body_sum = 0_u32;
    for (rid, body) in [
        (10_u64, level_body),
        (20_u64, fam_body),
        (21_u64, sym_body),
        (30_u64, mat_body),
    ] {
        if id64 {
            group_buf.extend_from_slice(&rid.to_le_bytes());
        } else {
            group_buf.extend_from_slice(&u32::try_from(rid).unwrap_or(0).to_le_bytes());
        }
        group_buf.extend_from_slice(&0_u32.to_le_bytes()); // channel 102 word
        let blen = u32::try_from(body.len()).unwrap();
        group_buf.extend_from_slice(&blen.to_le_bytes());
        group_buf.extend_from_slice(&body);
        group_buf.extend_from_slice(&blen.to_le_bytes());
        body_sum += blen;
    }

    let comp = gzip_encode(&group_buf);
    let mut part = vec![0x09, 0, 0, 0, 0, 0, 0, 0];
    // SegmentMarker for main doc channel 102.
    part.extend_from_slice(&segment_marker.to_le_bytes());
    part.extend_from_slice(&(1_u32 << 2).to_le_bytes()); // non-continued
    part.extend_from_slice(&4_u32.to_le_bytes()); // 4 objects
    let seg_sz = u32::try_from(8 + comp.len()).unwrap();
    part.extend_from_slice(&seg_sz.to_le_bytes());
    part.extend_from_slice(&body_sum.to_le_bytes());
    part.extend_from_slice(&102_u64.to_le_bytes());
    part.extend_from_slice(&comp);
    part.extend_from_slice(&segment_checkback.to_le_bytes());
    part.extend_from_slice(&seg_sz.to_le_bytes());

    // Optional embedded family keyed block.
    if let Some(key) = embedded_key {
        let mut fam_sym_body = Vec::new();
        fam_sym_body.extend_from_slice(&family_symbol.to_le_bytes());
        push_elem_base(&mut fam_sym_body, 5, -1, -1);
        fam_sym_body.extend_from_slice(&encode_u16str("NestedType"));
        push_id(&mut fam_sym_body, -2_000_023);

        let mut fg = Vec::new();
        if id64 {
            fg.extend_from_slice(&5_u64.to_le_bytes());
        } else {
            fg.extend_from_slice(&5_u32.to_le_bytes());
        }
        fg.extend_from_slice(&0_u32.to_le_bytes());
        let flen = u32::try_from(fam_sym_body.len()).unwrap();
        fg.extend_from_slice(&flen.to_le_bytes());
        fg.extend_from_slice(&fam_sym_body);
        fg.extend_from_slice(&flen.to_le_bytes());
        let fcomp = gzip_encode(&fg);
        let fseg_sz = u32::try_from(8 + fcomp.len()).unwrap();

        part.extend_from_slice(&content_marker.to_le_bytes());
        part.extend_from_slice(&u32::MAX.to_le_bytes());
        part.extend_from_slice(&content_key.to_le_bytes());
        part.extend_from_slice(&1_u32.to_le_bytes());
        part.extend_from_slice(&key);
        part.extend_from_slice(&segment_marker.to_le_bytes());
        part.extend_from_slice(&(1_u32 << 2).to_le_bytes());
        part.extend_from_slice(&1_u32.to_le_bytes());
        part.extend_from_slice(&fseg_sz.to_le_bytes());
        part.extend_from_slice(&flen.to_le_bytes());
        part.extend_from_slice(&102_u64.to_le_bytes());
        part.extend_from_slice(&fcomp);
        part.extend_from_slice(&segment_checkback.to_le_bytes());
        part.extend_from_slice(&fseg_sz.to_le_bytes());
    }

    // Terminal ContentMarker (token = 0, count = u32::MAX).
    part.extend_from_slice(&content_marker.to_le_bytes());
    part.extend_from_slice(&0_u32.to_le_bytes());
    part.extend_from_slice(&u32::MAX.to_le_bytes());

    let _ = is_family;
    (
        formats_stream,
        history_stream,
        elem_table_stream,
        inc_stream,
        part,
    )
}

/// Builds a synthetic Revit project with a valid schema, global tables, and
/// partition records for either 32-bit (`release <= 2023`) or 64-bit
/// (`release >= 2024`) element ids, optionally embedding a keyed family block.
pub(crate) fn synthetic_project_with_schema(
    release: u32,
    embedded_key: Option<[u8; 16]>,
) -> Vec<u8> {
    let year_str = release.to_string();
    let bfi = build_basic_file_info_v14(BasicFileInfoV14 {
        format_year: &year_str,
        build: "20240101_1200(x64)",
        last_save_path: "project.rvt",
        locale: "ENU",
        doc_guid: "5062665a-0adc-4989-9c79-ce906cd5b5d7",
        doc_inc: "1",
        author: "Autodesk Revit",
        client_app: "RevitApplication",
    });
    let proj_info =
        build_project_information_zip("Synthetic Building", &year_str, "Synthetic", "001");
    let preview = build_revit_preview_stream(&minimal_png(16, 16));
    let (formats, history, elem_table, inc, part) =
        build_synthetic_schema_and_tables(release, false, embedded_key);

    let mut content_docs_raw = vec![0_u8; 4];
    if let Some(key) = embedded_key {
        content_docs_raw.extend_from_slice(&key);
    }
    content_docs_raw.extend_from_slice(&[0_u8; 4]);
    let mut content_docs_stream = vec![0_u8; 8];
    content_docs_stream.extend_from_slice(&gzip_encode(&content_docs_raw));

    build_cfb(&[
        CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
        CfbNode::storage(
            "Global",
            vec![
                CfbNode::stream("History", &history),
                CfbNode::stream("ElemTable", &elem_table),
                CfbNode::stream("DocumentIncrementTable", &inc),
                CfbNode::stream("ContentDocuments", &content_docs_stream),
            ],
        ),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::stream("ProjectInformation", &proj_info),
    ])
}

/// Builds a synthetic Revit family (`.rfa`) with a valid schema, global
/// tables, and partition records.
pub(crate) fn synthetic_family_with_schema(release: u32) -> Vec<u8> {
    let year_str = release.to_string();
    let bfi = build_basic_file_info_v14(BasicFileInfoV14 {
        format_year: &year_str,
        build: "20240101_1200(x64)",
        last_save_path: "family.rfa",
        locale: "ENU",
        doc_guid: "dddf3e0e-b92e-4c55-8121-a336004c953a",
        doc_inc: "1",
        author: "Autodesk Revit",
        client_app: "RevitApplication",
    });
    let part_atom = build_part_atom_xml("Synthetic Family", "Doors", &year_str, Some(1));
    let preview = build_revit_preview_stream(&minimal_png(16, 16));
    let (formats, history, elem_table, inc, part) =
        build_synthetic_schema_and_tables(release, true, None);

    build_cfb(&[
        CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
        CfbNode::storage(
            "Global",
            vec![
                CfbNode::stream("History", &history),
                CfbNode::stream("ElemTable", &elem_table),
                CfbNode::stream("DocumentIncrementTable", &inc),
            ],
        ),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::stream("PartAtom", &part_atom),
    ])
}

/// Builds a `BasicFileInfo` v1 stream (Revit 2008–2009 layout).
pub(crate) fn build_basic_file_info_v1(build: &str, last_save_path: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.push(0);
    out.push(0);
    push_len_utf16(&mut out, "");
    push_len_utf16(&mut out, "");
    push_len_utf16(&mut out, build);
    push_len_utf16(&mut out, last_save_path);
    out.extend_from_slice(b"\r\n");
    push_utf16_line(&mut out, "Worksharing: Not enabled");
    push_utf16_line(&mut out, &format!("Revit Build: {build}"));
    push_utf16_line(&mut out, &format!("Last Save Path: {last_save_path}"));
    out.extend_from_slice(b"\r\n");
    out
}

/// Builds a `BasicFileInfo` v6 stream (Revit 2013–2014 layout) with an
/// intentionally odd-aligned UTF-16LE text section.
pub(crate) fn build_basic_file_info_v6(build: &str, last_save_path: &str, locale: &str) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&6_u32.to_le_bytes());
    out.push(0);
    out.push(0);
    push_len_utf16(&mut out, "");
    push_len_utf16(&mut out, "");
    push_len_utf16(&mut out, build);
    push_len_utf16(&mut out, last_save_path);
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.push(0);
    push_len_utf16(&mut out, "00000000-0000-0000-0000-000000000000");
    push_len_utf16(&mut out, locale);
    out.extend_from_slice(b"\r\n");
    out.push(0);
    push_utf16_line(&mut out, "Worksharing: Not enabled");
    push_utf16_line(&mut out, &format!("Revit Build: {build}"));
    push_utf16_line(&mut out, &format!("Last Save Path: {last_save_path}"));
    push_utf16_line(&mut out, &format!("Locale when saved: {locale}"));
    out
}

impl SchemaBuilder {
    /// Appends a class carrying a nested fixed-array field (`base = 13`),
    /// such as `EdgePnt.uv` (`[[f64; 2]; 2]`).
    pub(crate) fn add_class_nested_f64_2x2(&mut self, name: &str, field_name: &str) -> u16 {
        let tag = self.next_tag;
        self.next_tag += 1;
        self.buf.extend_from_slice(&0_u16.to_le_bytes());
        self.buf
            .extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        self.buf.extend_from_slice(name.as_bytes());
        self.buf.extend_from_slice(&0_u16.to_le_bytes());
        self.buf.extend_from_slice(&1_u32.to_le_bytes());
        self.buf.extend_from_slice(&1_u32.to_le_bytes());
        self.buf
            .extend_from_slice(&u32::try_from(field_name.len()).unwrap().to_le_bytes());
        self.buf.extend_from_slice(field_name.as_bytes());
        self.buf.extend_from_slice(&desc(13, 0x10).to_le_bytes());
        self.buf.extend_from_slice(&2_u32.to_le_bytes());
        let inner = "m_uv";
        self.buf
            .extend_from_slice(&u32::try_from(inner.len()).unwrap().to_le_bytes());
        self.buf.extend_from_slice(inner.as_bytes());
        self.buf.extend_from_slice(&desc(7, 0x10).to_le_bytes());
        self.buf.extend_from_slice(&2_u32.to_le_bytes());
        if self.guid_lists {
            self.buf.extend_from_slice(&0_u32.to_le_bytes());
        }
        tag
    }

    /// Appends a class with a single fixed-size pointer array (`modifier = 0x13`
    /// token-only backref or `0x10` inline) or multi-field fixed arrays.
    pub(crate) fn add_class_fixed_fields(
        &mut self,
        name: &str,
        parent_tag: u16,
        fields: &[(&str, u32, Option<u32>, Option<u16>)],
    ) -> u16 {
        let tag = self.next_tag;
        self.next_tag += 1;
        self.buf.extend_from_slice(&0_u16.to_le_bytes());
        self.buf
            .extend_from_slice(&u16::try_from(name.len()).unwrap().to_le_bytes());
        self.buf.extend_from_slice(name.as_bytes());
        self.buf.extend_from_slice(&parent_tag.to_le_bytes());
        self.buf.extend_from_slice(&1_u32.to_le_bytes());
        self.buf
            .extend_from_slice(&u32::try_from(fields.len()).unwrap().to_le_bytes());
        for &(fname, d, arr_len, ref_tag) in fields {
            self.buf
                .extend_from_slice(&u32::try_from(fname.len()).unwrap().to_le_bytes());
            self.buf.extend_from_slice(fname.as_bytes());
            self.buf.extend_from_slice(&d.to_le_bytes());
            if let Some(len) = arr_len {
                self.buf.extend_from_slice(&len.to_le_bytes());
            }
            if let Some(rt) = ref_tag {
                self.buf.extend_from_slice(&rt.to_le_bytes());
            }
        }
        if self.guid_lists {
            self.buf.extend_from_slice(&0_u32.to_le_bytes());
        }
        tag
    }
}
