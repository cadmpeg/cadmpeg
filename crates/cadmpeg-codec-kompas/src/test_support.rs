// SPDX-License-Identifier: Apache-2.0
//! Synthetic ASCON KOMPAS-3D (`.m3d`, `.a3d`, `.cdw`) ZIP and legacy OLE2
//! CFBF fixtures, plus competing foreign-format ZIP and OLE2 fixtures for
//! disambiguation tests.

use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::compound::{compound_fixture, directory_entry};
use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry, DEFLATE};

pub(crate) const M3D_META_INFO_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<MetaInfo kompasVersion="V22.0.5" application="KOMPAS-3D V22" docType="part">
  <FileInfo>
    <Property name="Created" value="2026-03-01T09:15:00Z"/>
    <Property name="Modified" value="2026-03-04T14:20:00Z"/>
    <Property name="Units" value="mm"/>
  </FileInfo>
</MetaInfo>
"#;

pub(crate) const M3D_META_PRODUCT_INFO_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<MetaProductInfo docType="m3d" designation="ASCN.711141.001" name="Flange Housing" author="A. Petrov" organization="Example Mechanical Bureau">
  <Properties>
    <Property name="Material" value="Steel 45 GOST 1050-2013"/>
    <Property name="Mass" value="2.45" unit="kg"/>
    <Property name="Density" value="7850" unit="kg/m3"/>
    <Property name="Volume" value="312.1" unit="cm3"/>
    <Property name="Comments" value="CNC machined flange"/>
  </Properties>
</MetaProductInfo>
"#;

pub(crate) const A3D_META_INFO_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<MetaInfo kompasVersion="V23.0.0" application="KOMPAS-3D V23" docType="assembly">
  <DocumentProperties>
    <Property name="Author" value="E. Sokolova"/>
    <Property name="Organization" value="Example Plant"/>
  </DocumentProperties>
</MetaInfo>
"#;

pub(crate) const A3D_META_PRODUCT_INFO_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<MetaProductInfo docType="a3d" designation="ASCN.301211.010" name="Gearbox Subassembly" mass="14.8 kg" material="Composite Assembly">
  <Objects>
    <Component fileName="parts/flange_housing.m3d" designation="ASCN.711141.001" name="Flange Housing" type="part"/>
    <Component fileName="parts\drive_shaft.m3d" designation="ASCN.715111.002" name="Drive Shaft" type="part"/>
    <SubAssembly fileName="sub/bearing_unit.a3d" designation="ASCN.304111.005" name="Bearing Unit"/>
  </Objects>
</MetaProductInfo>
"#;

pub(crate) const CDW_META_INFO_XML: &[u8] = br#"<?xml version="1.0" encoding="utf-8"?>
<MetaInfo kompasVersion="V22.0.5" application="KOMPAS-3D V22" docType="drawing">
  <DocumentInfo title="Flange Housing Drawing" designation="ASCN.711141.001" author="A. Petrov" organization="Example Mechanical Bureau"/>
  <Sheets>
    <Sheet name="Sheet 1 (A3)"/>
    <Sheet name="Sheet 2 (A4)"/>
  </Sheets>
  <References>
    <SourceModel fileName="models/flange_housing.m3d" designation="ASCN.711141.001" name="Flange Housing"/>
  </References>
</MetaInfo>
"#;

pub(crate) const C3D_STUB: &[u8] = b"C3D\x00Math3D\x00MbSolid\x00synthetic-brep-stream";
pub(crate) const GRAPHIC_STUB: &[u8] = b"KOMPAS-GRAPHIC-2D\x00\x01\x02\x03\x04";
pub(crate) const PNG_STUB: &[u8] = b"\x89PNG\r\n\x1a\n";

/// Modern KOMPAS-3D v17+ `.m3d` ZIP part package (with Stored and Deflate entries).
pub(crate) fn synthetic_m3d_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored("MetaInfo", M3D_META_INFO_XML),
        RawEntry::stored("MetaProductInfo", M3D_META_PRODUCT_INFO_XML),
        RawEntry::stored("Model", C3D_STUB),
        RawEntry::stored("Preview.png", PNG_STUB),
    ])
}

/// Modern KOMPAS-3D v17+ `.m3d` ZIP part with Deflate-compressed manifests and UTF-16LE `MetaProductInfo`.
pub(crate) fn synthetic_m3d_zip_deflated_utf16() -> Vec<u8> {
    let utf16_meta = encode_utf16le_with_bom(
        "<?xml version=\"1.0\" encoding=\"utf-16\"?>\
         <MetaProductInfo docType=\"Деталь\" designation=\"КМПС.001\" name=\"Вал приводной\" material=\"Сталь 40Х\" mass=\"1.25 kg\"/>",
    );
    archive(&[
        RawEntry::compressed(
            "MetaInfo",
            DEFLATE,
            &deflate_stored_block(M3D_META_INFO_XML),
            M3D_META_INFO_XML,
        ),
        RawEntry::compressed(
            "MetaProductInfo",
            DEFLATE,
            &deflate_stored_block(&utf16_meta),
            &utf16_meta,
        ),
        RawEntry::stored("Model/body.c3d", C3D_STUB),
    ])
}

/// Modern KOMPAS-3D v17+ `.a3d` ZIP assembly package referencing external parts and subassemblies.
pub(crate) fn synthetic_a3d_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored("MetaInfo", A3D_META_INFO_XML),
        RawEntry::stored("MetaProductInfo", A3D_META_PRODUCT_INFO_XML),
        RawEntry::stored("Model", C3D_STUB),
        RawEntry::stored("Preview.png", PNG_STUB),
    ])
}

/// Modern KOMPAS-3D v17+ `.cdw` ZIP 2D drawing package with sheets and a referenced `.m3d` source model.
pub(crate) fn synthetic_cdw_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored("MetaInfo", CDW_META_INFO_XML),
        RawEntry::stored("Graphic", GRAPHIC_STUB),
        RawEntry::stored("Stamp", b"GOST-2.104-STAMP"),
        RawEntry::stored("Preview.png", PNG_STUB),
    ])
}

/// Modern KOMPAS-3D ZIP with corrupted `MetaInfo` XML alongside valid `MetaProductInfo`.
pub(crate) fn synthetic_m3d_zip_corrupt_meta_info() -> Vec<u8> {
    archive(&[
        RawEntry::stored("MetaInfo", b"<MetaInfo><unclosed"),
        RawEntry::stored("MetaProductInfo", M3D_META_PRODUCT_INFO_XML),
        RawEntry::stored("Model", C3D_STUB),
    ])
}

/// Builds a canonical CFB v3 container with up to 3 regular-FAT streams (each padded to 4096 bytes).
fn build_ole2_cfb(streams: &[(&str, &[u8])]) -> Vec<u8> {
    const SECTOR: usize = 512;
    const FREE: u32 = 0xffff_ffff;
    const END: u32 = 0xffff_fffe;
    const FAT: u32 = 0xffff_fffd;

    assert!(!streams.is_empty() && streams.len() <= 3);
    let stream_sectors = 8usize; // 4096 bytes per stream -> regular FAT
    let total_data_sectors = streams.len() * stream_sectors;
    let fat_sector = u32::try_from(1 + total_data_sectors).expect("fat sector");
    let total_sectors = 1 + total_data_sectors + 1;

    let mut cfb = vec![0u8; SECTOR * (1 + total_sectors)];
    cfb[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut cfb, 24, 0x003e);
    put_u16(&mut cfb, 26, 3);
    put_u16(&mut cfb, 28, 0xfffe);
    put_u16(&mut cfb, 30, 9);
    put_u16(&mut cfb, 32, 6);
    put_u32(&mut cfb, 44, 1); // 1 FAT sector
    put_u32(&mut cfb, 48, 0); // first dir sector = 0
    put_u32(&mut cfb, 56, 4096); // mini stream cutoff
    put_u32(&mut cfb, 60, END); // first mini FAT = ENDOFCHAIN
    put_u32(&mut cfb, 68, END); // first DIFAT = ENDOFCHAIN
    for idx in 0..109 {
        put_u32(&mut cfb, 76 + idx * 4, FREE);
    }
    put_u32(&mut cfb, 76, fat_sector);

    // Sort streams by MS-CFB directory name ordering (UTF-16 length first, then
    // case-insensitive UTF-16 code units) so the sibling red-black tree is valid.
    let mut sorted: Vec<(&str, &[u8])> = streams.to_vec();
    sorted.sort_by(|(a, _), (b, _)| {
        let au: Vec<u16> = a.to_uppercase().encode_utf16().collect();
        let bu: Vec<u16> = b.to_uppercase().encode_utf16().collect();
        au.len().cmp(&bu.len()).then_with(|| au.cmp(&bu))
    });

    // Directory in sector 0 (bytes 512..1024).
    let dir = &mut cfb[SECTOR..SECTOR * 2];
    for entry in dir.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    let root_child = if sorted.len() == 3 { 2 } else { 1 };
    directory_entry(dir, 0, "Root Entry", 5, root_child, END, 0);

    for (idx, (name, data)) in sorted.iter().enumerate() {
        let dir_id = idx + 1;
        let first_sec = u32::try_from(1 + idx * stream_sectors).expect("first sector");
        let size = u64::try_from(data.len().max(4096)).expect("size");
        directory_entry(dir, dir_id, name, 2, FREE, first_sec, size);
    }
    if sorted.len() == 2 {
        // Entry 1 (black) -> right child Entry 2 (red)
        put_u32(dir, 128 + 72, 2);
        dir[2 * 128 + 67] = 0;
    } else if sorted.len() == 3 {
        // Entry 2 (black) -> left Entry 1 (black), right Entry 3 (black)
        put_u32(dir, 2 * 128 + 68, 1);
        put_u32(dir, 2 * 128 + 72, 3);
    }

    // Write stream data into data sectors.
    for (idx, (_, data)) in sorted.iter().enumerate() {
        let byte_start = SECTOR * (2 + idx * stream_sectors);
        let copy_len = data.len().min(4096);
        cfb[byte_start..byte_start + copy_len].copy_from_slice(&data[..copy_len]);
    }

    // FAT in `fat_sector`.
    let fat_byte_start = SECTOR * (1 + usize::try_from(fat_sector).expect("fat idx"));
    let fat = &mut cfb[fat_byte_start..fat_byte_start + SECTOR];
    fat.fill(0xff);
    put_u32(fat, 0, END); // sector 0 = directory
    for idx in 0..streams.len() {
        let base = 1 + idx * stream_sectors;
        for s in 0..stream_sectors - 1 {
            let sec = u32::try_from(base + s).expect("sec");
            put_u32(fat, (base + s) * 4, sec + 1);
        }
        put_u32(fat, (base + stream_sectors - 1) * 4, END);
    }
    put_u32(fat, usize::try_from(fat_sector).expect("fat idx") * 4, FAT);

    cfb
}

/// Builds a minimal OLE2 `\x05SummaryInformation` property set stream.
fn ole_summary_info(title: &str, author: &str, app_name: &str) -> Vec<u8> {
    let mut buf = vec![0u8; 48];
    put_u16(&mut buf, 0, 0xfffe); // byte order
    put_u16(&mut buf, 2, 0); // format
                             // FMTID_SummaryInformation
    buf[28..44].copy_from_slice(&[
        0xe0, 0x85, 0x9f, 0xf2, 0xf9, 0x4f, 0x68, 0x10, 0xab, 0x91, 0x08, 0x00, 0x2b, 0x27, 0xb3,
        0xd9,
    ]);
    put_u32(&mut buf, 24, 1); // section count
    put_u32(&mut buf, 44, 48); // section 0 offset

    let props: [(u32, &str); 3] = [(2, title), (4, author), (18, app_name)];
    // Section header (8) + 3 entries (24) = 32 bytes.
    let mut offset = 32u32;
    let mut header_part = Vec::new();
    let mut value_part = Vec::new();
    for (pid, text) in props {
        header_part.extend_from_slice(&pid.to_le_bytes());
        header_part.extend_from_slice(&offset.to_le_bytes());
        let mut raw = format!("{text}\0").into_bytes();
        let raw_len = u32::try_from(raw.len()).expect("len");
        while !raw.len().is_multiple_of(4) {
            raw.push(0);
        }
        value_part.extend_from_slice(&30u32.to_le_bytes()); // VT_LPSTR
        value_part.extend_from_slice(&raw_len.to_le_bytes());
        value_part.extend_from_slice(&raw);
        offset += 8 + u32::try_from(raw.len()).expect("padded len");
    }

    let section_size = offset;
    buf.extend_from_slice(&section_size.to_le_bytes());
    buf.extend_from_slice(&3u32.to_le_bytes());
    buf.extend_from_slice(&header_part);
    buf.extend_from_slice(&value_part);
    buf
}

/// Legacy KOMPAS-3D v16 OLE2 CFBF assembly container (`.a3d`) with `FileHeader`,
/// `Assembly` model payload, and `\x05SummaryInformation`.
pub(crate) fn synthetic_legacy_ole2_assembly() -> Vec<u8> {
    let file_header = b"KOMPAS-3D V16.1\0DocType=assembly\0Designation=ASCN.400001.000\0Organization=ASCON Test Bureau\0Material=Alloy 6061\0Mass=4.20 kg\0Density=2700 kg/m3\0";
    let assembly_stream = b"C3D\x00MbModel\x00parts\\bracket.m3d\0parts/pin.m3d\0";
    let summary = ole_summary_info("Legacy Pump Assembly", "I. Ivanov", "KOMPAS-3D V16.1");
    build_ole2_cfb(&[
        ("FileHeader", file_header),
        ("Assembly", assembly_stream),
        ("\x05SummaryInformation", &summary),
    ])
}

/// Legacy KOMPAS-3D OLE2 CFBF drawing container (`.cdw`) with `MetaInfo` XML and `Drawing` stream.
pub(crate) fn synthetic_legacy_ole2_drawing() -> Vec<u8> {
    let summary = ole_summary_info("Legacy Bracket Drawing", "N. Orlova", "KOMPAS-3D V15");
    build_ole2_cfb(&[
        ("MetaInfo", CDW_META_INFO_XML),
        ("Drawing", GRAPHIC_STUB),
        ("\x05SummaryInformation", &summary),
    ])
}

// --- Foreign ZIP fixtures for strict disambiguation ---

pub(crate) fn foreign_dwf_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored(
            "manifest.xml",
            br#"<?xml version="1.0"?><dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"/>"#,
        ),
        RawEntry::stored("com.autodesk.dwf.eModel_01/model.w3d", b";; HSF V10.00 \n"),
    ])
}

pub(crate) fn foreign_3dxml_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored(
            "Manifest.xml",
            br#"<?xml version="1.0"?><Manifest xmlns="http://www.3ds.com/xsd/3DXML"><Root>Part.3dxml</Root></Manifest>"#,
        ),
        RawEntry::stored("Part.3dxml", b"<Model_3dxml/>"),
    ])
}

pub(crate) fn foreign_fcstd_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored("Document.xml", b"<Document SchemaVersion=\"4\"/>"),
        RawEntry::stored("GuiDocument.xml", b"<Document/>"),
    ])
}

pub(crate) fn foreign_scdoc_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored("[Content_Types].xml", b"<Types/>"),
        RawEntry::stored("SpaceClaim/document.xml", b"<Document/>"),
    ])
}

pub(crate) fn foreign_ooxml_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored("[Content_Types].xml", b"<Types/>"),
        RawEntry::stored("_rels/.rels", b"<Relationships/>"),
        RawEntry::stored("word/document.xml", b"<w:document/>"),
    ])
}

pub(crate) fn foreign_generic_zip() -> Vec<u8> {
    archive(&[RawEntry::stored("readme.txt", b"just a plain zip archive")])
}

// --- Foreign OLE2 CFBF fixtures for strict disambiguation ---

fn single_stream_foreign_cfb(stream_name: &str) -> Vec<u8> {
    let mut cfb = compound_fixture();
    let dir = &mut cfb[512..1024];
    directory_entry(dir, 1, stream_name, 2, 0xffff_ffff, 1, 4096);
    cfb
}

pub(crate) fn foreign_solidworks_cfb() -> Vec<u8> {
    single_stream_foreign_cfb("SwXmlContents")
}

pub(crate) fn foreign_inventor_cfb() -> Vec<u8> {
    single_stream_foreign_cfb("RSeStorage")
}

pub(crate) fn foreign_alibre_cfb() -> Vec<u8> {
    let mut cfb = compound_fixture();
    let dir = &mut cfb[512..1024];
    directory_entry(dir, 1, "SAB_DATA", 2, 0xffff_ffff, 1, 4096);
    put_u32(dir, 128 + 72, 2);
    directory_entry(dir, 2, "STEP_DATA", 2, 0xffff_ffff, 0xffff_fffe, 0);
    cfb
}

pub(crate) fn foreign_ironcad_cfb() -> Vec<u8> {
    single_stream_foreign_cfb("Brep Data")
}

pub(crate) fn foreign_solidedge_cfb() -> Vec<u8> {
    single_stream_foreign_cfb("PSMroots")
}

pub(crate) fn foreign_revit_cfb() -> Vec<u8> {
    single_stream_foreign_cfb("BasicFileInfo")
}

pub(crate) fn foreign_nwd_cfb() -> Vec<u8> {
    single_stream_foreign_cfb("NwdDocument")
}

pub(crate) fn foreign_office_word_cfb() -> Vec<u8> {
    single_stream_foreign_cfb("WordDocument")
}

pub(crate) fn foreign_generic_cfb() -> Vec<u8> {
    let summary = ole_summary_info("Generic Doc", "Author", "Some Unrelated App");
    build_ole2_cfb(&[("\x05SummaryInformation", &summary)])
}

fn encode_utf16le_with_bom(text: &str) -> Vec<u8> {
    let mut out = vec![0xff, 0xfe];
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}
