// SPDX-License-Identifier: Apache-2.0
//! Synthetic `TopSolid` 7 (`.TopPrt`, `.TopAsm`), `TopSolid` 6 (`.top`), and
//! foreign-format fixtures for unit and integration tests.

use cadmpeg_test_support::bytes::{put_u16, put_u32};
use cadmpeg_test_support::compound::{compound_fixture, directory_entry};
use cadmpeg_test_support::zip_fixture::{archive, stored_archive, RawEntry};

pub(crate) const V7_PART_MANIFEST_XML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<TopSolidDocument xmlns="http://schemas.topsolid.com/v7/document" Version="7.18.400" DocumentType="Part">
  <Header>
    <Application>TopSolid 7.18</Application>
    <Author>M. Designer</Author>
    <Title>Bracket Housing</Title>
    <Subject>Machined Aluminium Mount</Subject>
    <Company>Example Manufacturing SAS</Company>
    <Units>mm</Units>
    <DocumentId>7a8b9c0d-1122-4334-8556-aabbccddeeff</DocumentId>
  </Header>
  <FeatureTree>
    <Operations Count="4"/>
  </FeatureTree>
  <BrepData Kernel="Parasolid"/>
</TopSolidDocument>
"#;

pub(crate) const V7_PDM_PROPERTIES_XML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<PdmProperties xmlns="http://schemas.topsolid.com/v7/pdm">
  <Property Name="PartNumber" Value="TS-BRK-0042"/>
  <Property Name="Revision" Value="B"/>
  <Property Name="LifecycleState" Value="Released"/>
  <Property Name="Project" Value="Actuator-2026"/>
</PdmProperties>
"#;

pub(crate) const V7_ASM_MANIFEST_XML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<AssemblyDocument xmlns="http://schemas.topsolid.com/v7/assembly" Version="7.19.100" DocumentType="Assembly">
  <Header>
    <Application>TopSolid 7.19</Application>
    <Author>A. Lead</Author>
    <Title>Valve Actuator Subassembly</Title>
    <Units>mm</Units>
  </Header>
  <AssemblyConstraints Count="3"/>
</AssemblyDocument>
"#;

pub(crate) const V7_ASM_CONSTRAINTS_XML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<AssemblyConstraints xmlns="http://schemas.topsolid.com/v7/assembly">
  <Constraint Name="Coaxial-1" Type="AxisOnAxis"/>
  <Constraint Name="PlaneMate-2" Type="PlaneOnPlane"/>
</AssemblyConstraints>
"#;

pub(crate) const EMBEDDED_PARASOLID_ASCII: &[u8] = concat!(
    "**ABCDEFGHIJKLMNOPQRSTUVWXYZ**\n",
    "**FILE\n",
    "**PART1;MC=TopSolid;MODLER=PARASOLID;SCH=SCH_3401176_13006;\n",
    "**END_OF_HEADER**\n",
    "synthetic-parasolid-body-records\n",
    "**END_OF_DATA**\n",
)
.as_bytes();

pub(crate) const EMBEDDED_PARASOLID_BINARY: &[u8] =
    b"PS\x00\x00\x00\x2f: TRANSMIT FILE (partition) created by TopSolid\x00\x00\x11SCH_3500100_35000\x00binary-body";

pub(crate) fn encode_utf16le(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2 + 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&[0, 0]);
    out
}

/// Synthetic `TopSolid` 7 `.TopPrt` ZIP package with XML manifest, PDM
/// properties, opaque feature tree, embedded ASCII Parasolid body, and preview.
pub(crate) fn synthetic_v7_part_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored("TopSolid/manifest.xml", V7_PART_MANIFEST_XML),
        RawEntry::stored("TopSolid/PdmProperties.xml", V7_PDM_PROPERTIES_XML),
        RawEntry::stored(
            "TopSolid/FeatureTree.bin",
            b"FeatureTree\0DesignOperation\0Extrude01\0",
        ),
        RawEntry::stored("TopSolid/BrepData.x_t", EMBEDDED_PARASOLID_ASCII),
        RawEntry::stored("TopSolid/Preview.png", b"\x89PNG\r\n\x1a\npreview"),
    ])
}

/// Synthetic `TopSolid` 7 `.TopAsm` ZIP package with assembly manifest,
/// constraints XML, and embedded binary Parasolid payload.
pub(crate) fn synthetic_v7_asm_zip() -> Vec<u8> {
    archive(&[
        RawEntry::stored("TopSolid.manifest", V7_ASM_MANIFEST_XML),
        RawEntry::stored(
            "TopSolid.Cad.Assembly/AssemblyConstraints.xml",
            V7_ASM_CONSTRAINTS_XML,
        ),
        RawEntry::stored("TopSolid.Kernel/BrepData.x_b", EMBEDDED_PARASOLID_BINARY),
    ])
}

/// Synthetic `TopSolid` 7 `.TopPrt` native binary stream with embedded ASCII and
/// binary Parasolid payloads.
pub(crate) fn synthetic_v7_part_stream() -> Vec<u8> {
    let mut out = b"TopSolid 7.18 TopPrt TopSolid.Cad.Design\n".to_vec();
    out.extend_from_slice(b"Title=Drive Shaft\0");
    out.extend_from_slice(b"Author=J. Martin\0");
    out.extend_from_slice(&encode_utf16le("PartNumber=TS-SHF-100"));
    out.extend_from_slice(b"FeatureTree\0ParametricHistory\0");
    out.extend_from_slice(EMBEDDED_PARASOLID_ASCII);
    out.extend_from_slice(b"\0\0\0\0");
    out.extend_from_slice(EMBEDDED_PARASOLID_BINARY);
    out
}

/// Synthetic `TopSolid` 7 `.TopAsm` binary-magic (`TS7\0`) stream.
pub(crate) fn synthetic_v7_asm_magic_stream() -> Vec<u8> {
    let mut out = b"TS7\x00TopSolid.Cad.Assembly 7.19 TopAsm\n".to_vec();
    out.extend_from_slice(b"Title=Gearbox Housing Assembly\0");
    out.extend_from_slice(b"Author=C. Laurent\0");
    out.extend_from_slice(b"AssemblyConstraints\0ComponentOccurrence\0");
    out.extend_from_slice(EMBEDDED_PARASOLID_BINARY);
    out
}

/// Synthetic legacy Missler `TopSolid` 6 `.top` binary stream container.
pub(crate) fn synthetic_v6_stream() -> Vec<u8> {
    let mut out = b"Missler TopSolid V6.24 Top6\n".to_vec();
    out.extend_from_slice(b"Title=Legacy Mold Base\0");
    out.extend_from_slice(b"Author=H. Dupont\0");
    out.extend_from_slice(b"FeatureTree\0TopSolidBrep\0");
    out.extend_from_slice(b"prefix\0SCH_2700161_27000\0tail");
    out
}

/// Builds a minimal valid OLE2 `\x05SummaryInformation` property set containing
/// LPSTR title, subject, author, and application name properties.
fn ole_summary_info_stream(title: &str, subject: &str, author: &str, app: &str) -> Vec<u8> {
    // Reserve section size (4) + prop count (4) + 4 entries * 8 = 40 bytes.
    let mut section = vec![0u8; 40];
    put_u32(&mut section, 4, 4);

    let props: [(u32, &str); 4] = [(2, title), (3, subject), (4, author), (18, app)];
    for (idx, (pid, text)) in props.iter().enumerate() {
        let val_offset = u32::try_from(section.len()).expect("small section");
        put_u32(&mut section, 8 + idx * 8, *pid);
        put_u32(&mut section, 12 + idx * 8, val_offset);

        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let len = u32::try_from(bytes.len()).expect("short prop");
        section.extend_from_slice(&30u32.to_le_bytes()); // VT_LPSTR
        section.extend_from_slice(&len.to_le_bytes());
        section.extend_from_slice(&bytes);
        while !section.len().is_multiple_of(4) {
            section.push(0);
        }
    }
    let section_len = u32::try_from(section.len()).expect("small section");
    put_u32(&mut section, 0, section_len);

    // 48-byte PropertySetStream header + section.
    let mut stream = vec![0u8; 48];
    put_u16(&mut stream, 0, 0xfffe); // byte order
    put_u16(&mut stream, 2, 0); // format
    put_u32(&mut stream, 24, 1); // section count
    put_u32(&mut stream, 44, 48); // section 0 offset
    stream.extend_from_slice(&section);
    stream
}

/// Builds a canonical CFB v3 container holding up to 3 regular-FAT 4096-byte streams.
fn build_cfb_with_streams(entries: &[(&str, &[u8])]) -> Vec<u8> {
    const SECTOR: usize = 512;
    const FREE: u32 = 0xffff_ffff;
    const END: u32 = 0xffff_fffe;
    const FAT: u32 = 0xffff_fffd;
    const STREAM_SECTORS: usize = 8; // 4096 bytes per stream (>= mini-stream cutoff)

    assert!((1..=3).contains(&entries.len()));
    let fat_sector = 1 + entries.len() * STREAM_SECTORS;
    let total_sectors = fat_sector + 1;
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
    put_u32(
        &mut cfb,
        76,
        u32::try_from(fat_sector).expect("small fat sector"),
    );

    // Directory in sector 0 (bytes 512..1024).
    let dir = &mut cfb[SECTOR..SECTOR * 2];
    for entry in dir.chunks_exact_mut(128) {
        entry[68..80].fill(0xff);
    }
    directory_entry(dir, 0, "Root Entry", 5, 1, END, 0);

    for (idx, (name, payload)) in entries.iter().enumerate() {
        let dir_id = idx + 1;
        let start_sector = 1 + idx * STREAM_SECTORS;
        directory_entry(
            dir,
            dir_id,
            name,
            2,
            FREE,
            u32::try_from(start_sector).expect("small sector"),
            4096,
        );
        if idx + 1 < entries.len() {
            put_u32(
                dir,
                dir_id * 128 + 72,
                u32::try_from(dir_id + 1).expect("small dir id"),
            );
        }
        assert!(payload.len() <= 4096);
    }

    // Copy stream payloads into their respective 8-sector runs.
    for (idx, (_, payload)) in entries.iter().enumerate() {
        let start_sector = 1 + idx * STREAM_SECTORS;
        let byte_start = SECTOR * (1 + start_sector);
        cfb[byte_start..byte_start + payload.len()].copy_from_slice(payload);
    }

    // Write FAT in `fat_sector`.
    let fat_byte_start = SECTOR * (1 + fat_sector);
    let fat = &mut cfb[fat_byte_start..fat_byte_start + SECTOR];
    fat.fill(0xff);
    put_u32(fat, 0, END); // sector 0: directory
    for idx in 0..entries.len() {
        let start = 1 + idx * STREAM_SECTORS;
        for step in 0..STREAM_SECTORS {
            let cur = start + step;
            let next = if step + 1 < STREAM_SECTORS {
                u32::try_from(cur + 1).expect("small sector")
            } else {
                END
            };
            put_u32(fat, cur * 4, next);
        }
    }
    put_u32(fat, fat_sector * 4, FAT);

    cfb
}

/// Synthetic legacy Missler `TopSolid` 6 `.top` OLE2 CFB container with
/// `TopSolid6` header stream, `TopSolidBrep` carrying an embedded Parasolid
/// ASCII transmit, and OLE2 `\x05SummaryInformation`.
pub(crate) fn synthetic_v6_cfb() -> Vec<u8> {
    let header_stream = b"Missler TopSolid V6.22\0Version=6.22\0FeatureTree\0PdmProperties\0";
    let mut brep_stream = b"TopSolidBrep\0\0\0\0".to_vec();
    brep_stream.extend_from_slice(EMBEDDED_PARASOLID_ASCII);
    let summary_stream = ole_summary_info_stream(
        "Mold Core Insert",
        "Injection Tooling",
        "P. Moreau",
        "Missler TopSolid 6.22",
    );

    build_cfb_with_streams(&[
        ("TopSolid6", header_stream),
        ("TopSolidBrep", &brep_stream),
        ("\x05SummaryInformation", &summary_stream),
    ])
}

/// Foreign OLE2 CFB builder with a single named root stream.
pub(crate) fn foreign_cfb_with_stream(stream_name: &str) -> Vec<u8> {
    let mut cfb = compound_fixture();
    let dir = &mut cfb[512..1024];
    directory_entry(dir, 1, stream_name, 2, 0xffff_ffff, 1, 4096);
    cfb
}

/// Generic markerless ZIP archive (not `TopSolid`).
pub(crate) fn generic_zip() -> Vec<u8> {
    stored_archive(&[("readme.txt", b"just a plain zip archive")])
}
