// SPDX-License-Identifier: Apache-2.0
//! Synthetic `AutoCAD` `.dwg` fixture builders for unit and integration tests.

use crate::checksum::{adler_dwg, crc16_dwg, crc32_ieee, r13_header_crc_xor};
use crate::compress::{RS_CODEWORD_LEN, RS_SYSTEM_DATA_LEN};
use crate::container::{
    R13_HEADER_SENTINEL, R2004_DATA_PAGE_HEADER_LEN, R2004_DATA_PAGE_MASK_KEY,
    R2004_DATA_PAGE_TYPE, R2004_FILE_ID, R2004_HEADER_LEN, R2004_HEADER_MASK, R2004_PAGE_BASE,
    R2004_SYS_PAGE_MAP_TYPE, R2004_SYS_SECTION_MAP_TYPE, R2007_DECOMPRESSED_HEADER_LEN,
    R2007_HEADER_LEN, R2007_PAGE_BASE,
};
use crate::metadata::{PREVIEW_END_SENTINEL, PREVIEW_START_SENTINEL};

/// Builds a synthetic R13/R14/R2000 (`AC1012`/`AC1014`/`AC1015`) `.dwg` file.
pub(crate) fn build_r13_dwg(
    version_tag: [u8; 6],
    with_preview: bool,
    corrupt_crc: bool,
) -> Vec<u8> {
    let locators: [(u8, u32, u32); 5] = [
        (0, 0x80, 16), // AcDb:Header
        (1, 0x90, 16), // AcDb:Classes
        (2, 0xA0, 16), // AcDb:Handles
        (3, 0, 0),
        (4, 0xB0, 4), // AcDb:Template
    ];
    let preview_offset: u32 = if with_preview { 0xC0 } else { 0 };

    let mut out = vec![0_u8; 0xC0];
    out[0x00..0x06].copy_from_slice(&version_tag);
    out[0x0B] = 0x0F;
    out[0x0C] = 0x01;
    out[0x0D..0x11].copy_from_slice(&preview_offset.to_le_bytes());
    out[0x13..0x15].copy_from_slice(&30_u16.to_le_bytes());
    out[0x15..0x19].copy_from_slice(&u32::try_from(locators.len()).unwrap().to_le_bytes());

    let mut off = 0x19;
    for (rec_no, seeker, size) in locators {
        out[off] = rec_no;
        out[off + 1..off + 5].copy_from_slice(&seeker.to_le_bytes());
        out[off + 5..off + 9].copy_from_slice(&size.to_le_bytes());
        off += 9;
    }
    let xor_mask = r13_header_crc_xor(u32::try_from(locators.len()).unwrap()).unwrap();
    let mut crc = crc16_dwg(0, &out[..off]) ^ xor_mask;
    if corrupt_crc {
        crc ^= 0x00FF;
    }
    out[off..off + 2].copy_from_slice(&crc.to_le_bytes());
    out[off + 2..off + 18].copy_from_slice(&R13_HEADER_SENTINEL);

    if with_preview {
        let preview = build_preview_block(preview_offset, false);
        out.extend_from_slice(&preview);
    }

    out
}

/// Encodes `raw` as a valid R2004 LZ77 literal-only compressed stream terminated
/// by `0x11`.
pub(crate) fn encode_r2004_literal_stream(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if raw.len() >= 4 {
        let rem = raw.len() - 3;
        if rem <= 0x0F {
            out.push(u8::try_from(rem).unwrap());
        } else {
            out.push(0x00);
            let mut extra = rem - 0x0F;
            while extra > 0xFF {
                out.push(0x00);
                extra -= 0xFF;
            }
            out.push(u8::try_from(extra).unwrap());
        }
        out.extend_from_slice(raw);
    }
    out.push(0x11);
    out
}

/// Optional fault injected into a synthetic R2004+ fixture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum R2004Fault {
    None,
    CorruptHeaderCrc,
    CorruptSysPageType,
    CorruptPreviewSentinel,
    HugeRlePageMap,
}

/// Options for synthesizing an R2004/R2010/R2013/R2018 paged `.dwg` file.
pub(crate) struct R2004FixtureSpec<'a> {
    pub(crate) version_tag: &'a [u8; 6],
    pub(crate) utf16_metadata: bool,
    pub(crate) security_flags: u32,
    pub(crate) with_acis_storage: bool,
    pub(crate) png_preview: bool,
    pub(crate) title: &'a str,
    pub(crate) author: &'a str,
    pub(crate) fault: R2004Fault,
}

impl Default for R2004FixtureSpec<'_> {
    fn default() -> Self {
        Self {
            version_tag: b"AC1032",
            utf16_metadata: true,
            security_flags: 0,
            with_acis_storage: true,
            png_preview: true,
            title: "Sample Bracket",
            author: "CAD Engineer",
            fault: R2004Fault::None,
        }
    }
}

struct SyntheticSection<'a> {
    name: &'a str,
    logical_size: u64,
    page_count: u32,
    max_page_size: u32,
    compressed: u32,
    encrypted: u32,
    pages: Vec<(u32, u32, u64)>,
}

/// Builds a synthetic R2004/R2010/R2013/R2018 paged `.dwg` document with real
/// masked data pages, Adler checksums, LZ77 system maps, preview, summary info,
/// and app info.
pub(crate) fn build_r2004_dwg(spec: &R2004FixtureSpec<'_>) -> Vec<u8> {
    let mut file = vec![0_u8; R2004_HEADER_LEN];
    file[0x00..0x06].copy_from_slice(spec.version_tag);
    file[0x0B] = 0x06;
    file[0x0C] = 0x03;
    file[0x11] = 33;
    file[0x12] = 0;
    file[0x13..0x15].copy_from_slice(&30_u16.to_le_bytes());
    file[0x18..0x1C].copy_from_slice(&spec.security_flags.to_le_bytes());
    file[0x28..0x2C].copy_from_slice(&0x0000_0080_u32.to_le_bytes());

    let mut page_records: Vec<(i32, u32)> = Vec::new();
    let mut section_entries: Vec<SyntheticSection<'_>> = Vec::new();

    // Page 1: AcDb:SummaryInfo (uncompressed)
    let summary_offset = file.len();
    let summary_addr = u32::try_from(summary_offset + R2004_DATA_PAGE_HEADER_LEN).unwrap();
    let summary_payload = build_summary_info_payload(spec.title, spec.author, spec.utf16_metadata);
    let summary_page_size = append_r2004_data_page(&mut file, 1, &summary_payload);
    page_records.push((1, summary_page_size));
    section_entries.push(SyntheticSection {
        name: "AcDb:SummaryInfo",
        logical_size: u64::try_from(summary_payload.len()).unwrap(),
        page_count: 1,
        max_page_size: 0x100,
        compressed: 1,
        encrypted: u32::from((spec.security_flags & 2) != 0),
        pages: vec![(1, u32::try_from(summary_payload.len()).unwrap(), 0)],
    });

    // Page 2: AcDb:Preview (uncompressed)
    let preview_page_offset = file.len();
    let preview_addr = u32::try_from(preview_page_offset + R2004_DATA_PAGE_HEADER_LEN).unwrap();
    let mut preview_payload = build_preview_block(preview_addr, spec.png_preview);
    if spec.fault == R2004Fault::CorruptPreviewSentinel {
        preview_payload[0] ^= 0xFF;
    }
    let preview_page_size = append_r2004_data_page(&mut file, 2, &preview_payload);
    page_records.push((2, preview_page_size));
    section_entries.push(SyntheticSection {
        name: "AcDb:Preview",
        logical_size: u64::try_from(preview_payload.len()).unwrap(),
        page_count: 1,
        max_page_size: 0x400,
        compressed: 1,
        encrypted: u32::from((spec.security_flags & 2) != 0),
        pages: vec![(2, u32::try_from(preview_payload.len()).unwrap(), 0)],
    });

    // Page 3: AcDb:AppInfo (uncompressed)
    let appinfo_payload = build_app_info_payload(spec.utf16_metadata);
    let appinfo_page_size = append_r2004_data_page(&mut file, 3, &appinfo_payload);
    page_records.push((3, appinfo_page_size));
    section_entries.push(SyntheticSection {
        name: "AcDb:AppInfo",
        logical_size: u64::try_from(appinfo_payload.len()).unwrap(),
        page_count: 1,
        max_page_size: 0x300,
        compressed: 1,
        encrypted: 0,
        pages: vec![(3, u32::try_from(appinfo_payload.len()).unwrap(), 0)],
    });

    // Logical AcDb:AcDbObjects and AcDb:Header (compressed data sections)
    section_entries.push(SyntheticSection {
        name: "AcDb:AcDbObjects",
        logical_size: 2048,
        page_count: 0,
        max_page_size: 0x7400,
        compressed: 2,
        encrypted: 0,
        pages: Vec::new(),
    });
    section_entries.push(SyntheticSection {
        name: "AcDb:Header",
        logical_size: 512,
        page_count: 0,
        max_page_size: 0x7400,
        compressed: 2,
        encrypted: 0,
        pages: Vec::new(),
    });
    if spec.with_acis_storage {
        section_entries.push(SyntheticSection {
            name: "AcDb:AcDsPrototype_1b",
            logical_size: 4096,
            page_count: 0,
            max_page_size: 0x7400,
            compressed: 2,
            encrypted: 0,
            pages: Vec::new(),
        });
    }

    // Build Section Map raw payload
    let mut sm_raw = Vec::new();
    let num_desc = u32::try_from(section_entries.len()).unwrap();
    sm_raw.extend_from_slice(&num_desc.to_le_bytes());
    sm_raw.extend_from_slice(&2_u32.to_le_bytes());
    sm_raw.extend_from_slice(&0x7400_u32.to_le_bytes());
    sm_raw.extend_from_slice(&0_u32.to_le_bytes());
    sm_raw.extend_from_slice(&num_desc.to_le_bytes());

    for (idx, sec) in section_entries.iter().enumerate() {
        sm_raw.extend_from_slice(&sec.logical_size.to_le_bytes());
        sm_raw.extend_from_slice(&sec.page_count.to_le_bytes());
        sm_raw.extend_from_slice(&sec.max_page_size.to_le_bytes());
        sm_raw.extend_from_slice(&1_u32.to_le_bytes());
        sm_raw.extend_from_slice(&sec.compressed.to_le_bytes());
        sm_raw.extend_from_slice(&u32::try_from(idx + 1).unwrap().to_le_bytes());
        sm_raw.extend_from_slice(&sec.encrypted.to_le_bytes());
        let mut name_buf = [0_u8; 64];
        name_buf[..sec.name.len()].copy_from_slice(sec.name.as_bytes());
        sm_raw.extend_from_slice(&name_buf);
        for (pnum, dsz, soff) in &sec.pages {
            sm_raw.extend_from_slice(&pnum.to_le_bytes());
            sm_raw.extend_from_slice(&dsz.to_le_bytes());
            sm_raw.extend_from_slice(&soff.to_le_bytes());
        }
    }

    // Page 4: System Section Map
    let sm_id: u32 = 4;
    let sm_comp = encode_r2004_literal_stream(&sm_raw);
    let sm_page_size = append_r2004_system_page(
        &mut file,
        R2004_SYS_SECTION_MAP_TYPE,
        u32::try_from(sm_raw.len()).unwrap(),
        &sm_comp,
    );
    page_records.push((4, sm_page_size));

    // Page 5: System Section Page Map
    let pm_offset = file.len();
    let (pm_decomp_len, pm_comp) = if spec.fault == R2004Fault::HugeRlePageMap {
        // Compress 300,000 zero bytes in ~20 bytes using R2004 RLE back-reference
        // so it exceeds MAX_DIRECTORY_WORK (262,144) on small inputs.
        let mut rle = vec![0x01, 0, 0, 0, 0]; // 4 literal zero bytes
        for _ in 0..30 {
            // opcode 0x20: long_len = 0x00 * 39 + 0x20 => 39*255 + 32 = 9977 + 0x21 = 10010 bytes
            rle.push(0x20);
            rle.extend(std::iter::repeat_n(0x00, 39));
            rle.push(0x20);
            // two-byte offset = 0 (back_dist = 1), lit = 0
            rle.push(0x00);
            rle.push(0x00);
        }
        rle.push(0x11);
        (310_000_u32, rle)
    } else {
        let mut pm_raw = Vec::new();
        for (pnum, psz) in &page_records {
            pm_raw.extend_from_slice(&pnum.to_le_bytes());
            pm_raw.extend_from_slice(&psz.to_le_bytes());
        }
        (
            u32::try_from(pm_raw.len()).unwrap(),
            encode_r2004_literal_stream(&pm_raw),
        )
    };
    let pm_type = if spec.fault == R2004Fault::CorruptSysPageType {
        0xDEAD_BEEF
    } else {
        R2004_SYS_PAGE_MAP_TYPE
    };
    let _pm_page_size = append_r2004_system_page(&mut file, pm_type, pm_decomp_len, &pm_comp);

    // Populate metadata addresses
    file[0x0D..0x11].copy_from_slice(&preview_addr.to_le_bytes());
    file[0x20..0x24].copy_from_slice(&summary_addr.to_le_bytes());

    // Build and encrypt 0x6C header data at 0x80..0xEC
    let mut hdr = [0_u8; 0x6C];
    hdr[0x00..0x0C].copy_from_slice(R2004_FILE_ID);
    hdr[0x10..0x14].copy_from_slice(&0x6C_u32.to_le_bytes());
    hdr[0x14..0x18].copy_from_slice(&0x04_u32.to_le_bytes());
    hdr[0x50..0x54].copy_from_slice(&5_u32.to_le_bytes());
    let pm_rel = u64::try_from(pm_offset).unwrap() - R2004_PAGE_BASE;
    hdr[0x54..0x5C].copy_from_slice(&pm_rel.to_le_bytes());
    hdr[0x5C..0x60].copy_from_slice(&sm_id.to_le_bytes());
    let mut crc = crc32_ieee(&hdr);
    if spec.fault == R2004Fault::CorruptHeaderCrc {
        crc ^= 0x1234_5678;
    }
    hdr[0x68..0x6C].copy_from_slice(&crc.to_le_bytes());

    for i in 0..0x6C {
        file[0x80 + i] = hdr[i] ^ R2004_HEADER_MASK[i];
    }

    file
}

/// Builds a synthetic R2007 (`AC1021`) `.dwg` file with Reed-Solomon(255,239)
/// uncompressed file header, page map, section map, preview, and summary info.
pub(crate) fn build_r2007_dwg(mismatch_file_size: bool) -> Vec<u8> {
    let mut file = vec![0_u8; R2007_HEADER_LEN];
    file[0x00..0x06].copy_from_slice(b"AC1021");
    file[0x0B] = 0x32;
    file[0x0C] = 0x03;
    file[0x11] = 33;
    file[0x12] = 0;
    file[0x13..0x15].copy_from_slice(&30_u16.to_le_bytes());
    file[0x28..0x2C].copy_from_slice(&0x0000_0080_u32.to_le_bytes());

    // Build Section Map raw payload (AcDb:Header + AcDb:AcDbObjects + AcDb:SummaryInfo)
    let mut sm_raw = Vec::new();
    for (name, lsz, encoding) in [
        ("AcDb:SummaryInfo", 64_u64, 1_u64),
        ("AcDb:Header", 512_u64, 4_u64),
        ("AcDb:AcDbObjects", 1024_u64, 4_u64),
    ] {
        let mut utf16 = Vec::new();
        for ch in name.encode_utf16() {
            utf16.extend_from_slice(&ch.to_le_bytes());
        }
        utf16.extend_from_slice(&0_u16.to_le_bytes());
        sm_raw.extend_from_slice(&lsz.to_le_bytes()); // data size
        sm_raw.extend_from_slice(&0xF800_u64.to_le_bytes()); // max size
        sm_raw.extend_from_slice(&0_u64.to_le_bytes()); // encryption
        sm_raw.extend_from_slice(&0_u64.to_le_bytes()); // hash code
        sm_raw.extend_from_slice(&u64::try_from(utf16.len()).unwrap().to_le_bytes());
        sm_raw.extend_from_slice(&0_u64.to_le_bytes()); // unknown
        sm_raw.extend_from_slice(&encoding.to_le_bytes());
        sm_raw.extend_from_slice(&0_u64.to_le_bytes()); // num pages
        sm_raw.extend_from_slice(&utf16);
    }

    let sm_aligned = (sm_raw.len() + 7) & !7;
    let sm_blocks = sm_aligned.div_ceil(RS_SYSTEM_DATA_LEN).max(1);
    let sm_rs = encode_rs_interleaved(&sm_raw, sm_blocks, RS_SYSTEM_DATA_LEN);
    let sm_page_size = align_up_0x20(sm_rs.len().max(0x400));

    // Page 1 (at 0x480): Page Map; Page 2: Section Map; Page 3: SummaryInfo; Page 4: Preview
    let pm_page_size = 0x400_usize;
    let summary_payload = build_summary_info_payload("R2007 Part", "Drafting", true);
    let summary_page_size = align_up_0x20(summary_payload.len().max(0x80));

    let preview_offset =
        u32::try_from(R2007_HEADER_LEN + pm_page_size + sm_page_size + summary_page_size).unwrap();
    let preview_payload = build_preview_block(preview_offset, false);
    let preview_page_size = align_up_0x20(preview_payload.len().max(0x400));

    let mut pm_raw = Vec::new();
    for (sz, id) in [
        (pm_page_size, 1_i64),
        (sm_page_size, 2_i64),
        (summary_page_size, 3_i64),
        (preview_page_size, 4_i64),
    ] {
        pm_raw.extend_from_slice(&u64::try_from(sz).unwrap().to_le_bytes());
        pm_raw.extend_from_slice(&id.to_le_bytes());
    }
    let pm_aligned = (pm_raw.len() + 7) & !7;
    let pm_blocks = pm_aligned.div_ceil(RS_SYSTEM_DATA_LEN).max(1);
    let pm_rs = encode_rs_interleaved(&pm_raw, pm_blocks, RS_SYSTEM_DATA_LEN);

    // Append Page 1 (Page Map)
    let pm_start = file.len();
    file.extend_from_slice(&pm_rs);
    file.resize(pm_start + pm_page_size, 0);

    // Append Page 2 (Section Map)
    let sm_start = file.len();
    file.extend_from_slice(&sm_rs);
    file.resize(sm_start + sm_page_size, 0);

    // Append Page 3 (SummaryInfo)
    let sum_start = file.len();
    file[0x20..0x24].copy_from_slice(&u32::try_from(sum_start).unwrap().to_le_bytes());
    file.extend_from_slice(&summary_payload);
    file.resize(sum_start + summary_page_size, 0);

    // Append Page 4 (Preview)
    let prev_start = file.len();
    file[0x0D..0x11].copy_from_slice(&u32::try_from(prev_start).unwrap().to_le_bytes());
    file.extend_from_slice(&preview_payload);
    file.resize(prev_start + preview_page_size, 0);

    // Build uncompressed 0x110-byte R2007 File Header (negative compr_len = -0x110)
    let mut hdr = vec![0_u8; R2007_DECOMPRESSED_HEADER_LEN];
    hdr[0x00..0x08].copy_from_slice(&0x70_u64.to_le_bytes());
    let declared_file_size = if mismatch_file_size {
        u64::try_from(file.len()).unwrap() + 128
    } else {
        u64::try_from(file.len()).unwrap()
    };
    hdr[0x08..0x10].copy_from_slice(&declared_file_size.to_le_bytes());
    hdr[0x18..0x20].copy_from_slice(&1_u64.to_le_bytes()); // pm correction factor
    hdr[0x38..0x40]
        .copy_from_slice(&(u64::try_from(pm_start).unwrap() - R2007_PAGE_BASE).to_le_bytes());
    hdr[0x40..0x48].copy_from_slice(&1_u64.to_le_bytes()); // pm id
    let pm_len_u64 = u64::try_from(pm_raw.len()).unwrap();
    hdr[0x50..0x58].copy_from_slice(&pm_len_u64.to_le_bytes());
    hdr[0x58..0x60].copy_from_slice(&pm_len_u64.to_le_bytes());
    let sm_len_u64 = u64::try_from(sm_raw.len()).unwrap();
    hdr[0xB0..0xB8].copy_from_slice(&sm_len_u64.to_le_bytes());
    hdr[0xC0..0xC8].copy_from_slice(&2_u64.to_le_bytes()); // sm id
    hdr[0xC8..0xD0].copy_from_slice(&sm_len_u64.to_le_bytes());
    hdr[0xD8..0xE0].copy_from_slice(&1_u64.to_le_bytes()); // sm correction factor
    hdr[0xE8..0xF0].copy_from_slice(&0x0006_0100_u64.to_le_bytes());

    let mut pre_rs = vec![0_u8; 3 * RS_SYSTEM_DATA_LEN];
    let neg_len = -i32::try_from(R2007_DECOMPRESSED_HEADER_LEN).unwrap();
    pre_rs[0x18..0x1C].copy_from_slice(&neg_len.to_le_bytes());
    pre_rs[0x20..0x20 + R2007_DECOMPRESSED_HEADER_LEN].copy_from_slice(&hdr);

    let encoded_hdr = encode_rs_interleaved(&pre_rs, 3, RS_SYSTEM_DATA_LEN);
    file[0x80..0x80 + encoded_hdr.len()].copy_from_slice(&encoded_hdr);

    file
}

fn align_up_0x20(n: usize) -> usize {
    (n + 0x1F) & !0x1F
}

fn append_r2004_data_page(file: &mut Vec<u8>, sec_num: u32, payload: &[u8]) -> u32 {
    let page_offset = file.len();
    let page_size = align_up_0x20(R2004_DATA_PAGE_HEADER_LEN + payload.len());
    let data_csum = adler_dwg(0, payload);

    let mut hdr_plain = [0_u8; R2004_DATA_PAGE_HEADER_LEN];
    hdr_plain[0x00..0x04].copy_from_slice(&R2004_DATA_PAGE_TYPE.to_le_bytes());
    hdr_plain[0x04..0x08].copy_from_slice(&sec_num.to_le_bytes());
    hdr_plain[0x08..0x0C].copy_from_slice(&u32::try_from(payload.len()).unwrap().to_le_bytes());
    hdr_plain[0x0C..0x10].copy_from_slice(&u32::try_from(page_size).unwrap().to_le_bytes());
    hdr_plain[0x1C..0x20].copy_from_slice(&data_csum.to_le_bytes());
    let hdr_csum = adler_dwg(data_csum, &hdr_plain);
    hdr_plain[0x18..0x1C].copy_from_slice(&hdr_csum.to_le_bytes());

    let mask = R2004_DATA_PAGE_MASK_KEY ^ u32::try_from(page_offset & 0xFFFF_FFFF).unwrap();
    for chunk in hdr_plain.chunks_exact_mut(4) {
        let word = u32::from_le_bytes(chunk.try_into().unwrap()) ^ mask;
        chunk.copy_from_slice(&word.to_le_bytes());
    }

    file.extend_from_slice(&hdr_plain);
    file.extend_from_slice(payload);
    file.resize(page_offset + page_size, 0);
    u32::try_from(page_size).unwrap()
}

fn append_r2004_system_page(
    file: &mut Vec<u8>,
    page_type: u32,
    decomp_size: u32,
    comp_payload: &[u8],
) -> u32 {
    let page_offset = file.len();
    let mut hdr = [0_u8; 0x14];
    hdr[0x00..0x04].copy_from_slice(&page_type.to_le_bytes());
    hdr[0x04..0x08].copy_from_slice(&decomp_size.to_le_bytes());
    hdr[0x08..0x0C].copy_from_slice(&u32::try_from(comp_payload.len()).unwrap().to_le_bytes());
    hdr[0x0C..0x10].copy_from_slice(&2_u32.to_le_bytes());
    let csum = adler_dwg(adler_dwg(0, &hdr), comp_payload);
    hdr[0x10..0x14].copy_from_slice(&csum.to_le_bytes());

    file.extend_from_slice(&hdr);
    file.extend_from_slice(comp_payload);
    let page_size = align_up_0x20(0x14 + comp_payload.len());
    file.resize(page_offset + page_size, 0);
    u32::try_from(page_size).unwrap()
}

fn build_preview_block(base_abs_offset: u32, png: bool) -> Vec<u8> {
    let img_bytes: &[u8] = if png {
        b"\x89PNG\r\n\x1a\nFAKEPNG"
    } else {
        b"\x28\x00\x00\x00FAKEBMPHEADER"
    };
    let code: u8 = if png { 6 } else { 2 };
    let img_start = base_abs_offset + 16 + 4 + 1 + 9;
    let overall_size = 1 + 9 + u32::try_from(img_bytes.len()).unwrap();

    let mut out = Vec::new();
    out.extend_from_slice(&PREVIEW_START_SENTINEL);
    out.extend_from_slice(&overall_size.to_le_bytes());
    out.push(1);
    out.push(code);
    out.extend_from_slice(&img_start.to_le_bytes());
    out.extend_from_slice(&u32::try_from(img_bytes.len()).unwrap().to_le_bytes());
    out.extend_from_slice(img_bytes);
    out.extend_from_slice(&PREVIEW_END_SENTINEL);
    out
}

fn push_meta_string(out: &mut Vec<u8>, s: &str, utf16: bool) {
    if utf16 {
        let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        out.extend_from_slice(&u16::try_from(units.len()).unwrap().to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
    } else {
        let mut bytes = s.as_bytes().to_vec();
        bytes.push(0);
        out.extend_from_slice(&u16::try_from(bytes.len()).unwrap().to_le_bytes());
        out.extend_from_slice(&bytes);
    }
}

fn build_summary_info_payload(title: &str, author: &str, utf16: bool) -> Vec<u8> {
    let mut out = Vec::new();
    push_meta_string(&mut out, title, utf16);
    push_meta_string(&mut out, "", utf16); // subject
    push_meta_string(&mut out, author, utf16);
    push_meta_string(&mut out, "", utf16); // keywords
    push_meta_string(&mut out, "", utf16); // comments
    push_meta_string(&mut out, "cadmpeg-test", utf16);
    push_meta_string(&mut out, "1", utf16);
    push_meta_string(&mut out, "", utf16); // hyperlink
    out.extend_from_slice(&[0_u8; 24]); // timestamps
    out.extend_from_slice(&2_u16.to_le_bytes()); // custom property count
    out
}

fn build_app_info_payload(utf16: bool) -> Vec<u8> {
    let mut out = Vec::new();
    if utf16 {
        out.extend_from_slice(&3_u32.to_le_bytes());
        push_meta_string(&mut out, "AppInfoDataList", true);
        out.extend_from_slice(&3_u32.to_le_bytes());
        out.extend_from_slice(&[0_u8; 16]);
        push_meta_string(&mut out, "24.0", true);
        out.extend_from_slice(&[0_u8; 16]);
        push_meta_string(&mut out, "Drawing", true);
        out.extend_from_slice(&[0_u8; 16]);
        push_meta_string(&mut out, "AutoCAD", true);
    } else {
        push_meta_string(&mut out, "AppInfoDataList", false);
        out.extend_from_slice(&2_u32.to_le_bytes());
        push_meta_string(&mut out, "4001", false);
        push_meta_string(&mut out, "AutoCAD 2004", false);
        push_meta_string(&mut out, "16.0", false);
    }
    out
}

fn encode_rs_interleaved(data: &[u8], blocks: usize, k: usize) -> Vec<u8> {
    let mut padded = data.to_vec();
    padded.resize(blocks * k, 0);
    let mut out = vec![0_u8; blocks * RS_CODEWORD_LEN];
    for b in 0..blocks {
        for i in 0..k {
            out[i * blocks + b] = padded[b * k + i];
        }
    }
    out
}
