// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the pre-R13 legacy DWG reader using synthetic byte buffers.

use cadmpeg_core::decode::{View, WorkBudget};

use super::eed::{parse_eed, LegacyEedItem};
use super::entities::{
    LegacyDimensionKind, LegacyEntityKind, LegacyEntitySection, LegacyPolylineKind,
    LegacyVertexKind,
};
use super::header::{
    LEGACY_EARLY_VARS_OFFSET, LEGACY_HEADER_VARS_OFFSET, LEGACY_TABLE_DIR_OFFSET, SECTION_SIZE_MASK,
};
use super::sentinels::{legacy_crc16, LegacySentinel};
use super::{parse_legacy, probe_version, LegacyVersion};

fn push_f64(buf: &mut Vec<u8>, v: f64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn push_p2(buf: &mut Vec<u8>, x: f64, y: f64) {
    push_f64(buf, x);
    push_f64(buf, y);
}

fn push_p3(buf: &mut Vec<u8>, x: f64, y: f64, z: f64) {
    push_f64(buf, x);
    push_f64(buf, y);
    push_f64(buf, z);
}

fn push_fixed(buf: &mut Vec<u8>, s: &str, len: usize) {
    let mut slot = vec![0_u8; len];
    let bytes = s.as_bytes();
    let copy_len = bytes.len().min(len);
    slot[..copy_len].copy_from_slice(&bytes[..copy_len]);
    buf.extend_from_slice(&slot);
}

fn push_tv(buf: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    buf.extend_from_slice(&u16::try_from(bytes.len()).unwrap().to_le_bytes());
    buf.extend_from_slice(bytes);
}

fn push_crc16(buf: &mut Vec<u8>, start: usize) {
    let crc = legacy_crc16(&buf[start..]);
    buf.extend_from_slice(&crc.to_le_bytes());
}

fn frame_r11_entity(raw_type: u8, flag: u8, body: &[u8]) -> Vec<u8> {
    let total = 4 + body.len() + 2;
    let mut rec = Vec::with_capacity(total);
    rec.push(raw_type);
    rec.push(flag);
    rec.extend_from_slice(&u16::try_from(total).unwrap().to_le_bytes());
    rec.extend_from_slice(body);
    push_crc16(&mut rec, 0);
    rec
}

fn build_r11_table_record(flag: u8, name: &str, payload: &[u8]) -> Vec<u8> {
    let mut rec = Vec::with_capacity(1 + 32 + 2 + payload.len() + 2);
    rec.push(flag);
    push_fixed(&mut rec, name, 32);
    rec.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    rec.extend_from_slice(payload);
    push_crc16(&mut rec, 0);
    rec
}

fn write_table_loc(buf: &mut [u8], off: usize, rec_size: usize, count: i16, addr: usize) {
    buf[off..off + 2].copy_from_slice(&u16::try_from(rec_size).unwrap().to_le_bytes());
    buf[off + 2..off + 4].copy_from_slice(&count.to_le_bytes());
    buf[off + 4..off + 6].copy_from_slice(&0_u16.to_le_bytes());
    buf[off + 6..off + 10].copy_from_slice(&u32::try_from(addr).unwrap().to_le_bytes());
}

pub(crate) fn build_synthetic_ac140() -> Vec<u8> {
    let mut buf = vec![0_u8; LEGACY_EARLY_VARS_OFFSET];
    buf[0..6].copy_from_slice(b"AC1.40");
    push_p3(&mut buf, 0.0, 0.0, 0.0); // INSBASE
    let dwg_size_off = buf.len();
    buf.extend_from_slice(&0_u32.to_le_bytes()); // dwg_size placeholder
    buf.extend_from_slice(&4_u16.to_le_bytes()); // num_entities
    push_p3(&mut buf, 0.0, 0.0, 0.0); // EXTMIN
    push_p3(&mut buf, 10.0, 8.0, 0.0); // EXTMAX
    push_p2(&mut buf, 0.0, 0.0); // LIMMIN
    push_p2(&mut buf, 12.0, 9.0); // LIMMAX
    push_p3(&mut buf, 6.0, 4.5, 0.0); // VIEWCTR
    push_f64(&mut buf, 9.0); // VIEWSIZE
    buf.extend_from_slice(&0_u16.to_le_bytes()); // SNAPMODE
    push_f64(&mut buf, 1.0); // SNAPUNIT
    buf.extend_from_slice(&0_u16.to_le_bytes()); // GRIDMODE
    push_f64(&mut buf, 0.5); // GRIDUNIT
    buf.extend_from_slice(&0_u16.to_le_bytes()); // ORTHOMODE
    buf.extend_from_slice(&1_u16.to_le_bytes()); // REGENMODE
    buf.extend_from_slice(&1_u16.to_le_bytes()); // FILLMODE
    push_f64(&mut buf, 0.5); // TEXTSIZE
    push_f64(&mut buf, 0.25); // TRACEWID
    buf.extend_from_slice(&1_i16.to_le_bytes()); // CLAYER
    buf.extend_from_slice(&7_u16.to_le_bytes()); // CECOLOR
    for _ in 0..128 {
        buf.extend_from_slice(&7_u16.to_le_bytes());
    }
    push_f64(&mut buf, 0.1); // DIMARROW
    push_f64(&mut buf, 1.25); // aspect_ratio
    buf.extend_from_slice(&2_u16.to_le_bytes()); // LUNITS
    buf.extend_from_slice(&4_u16.to_le_bytes()); // LUPREC
    buf.extend_from_slice(&0_u16.to_le_bytes()); // DIMTOL
    buf.extend_from_slice(&0_u16.to_le_bytes()); // DIMLIM
    buf.extend_from_slice(&0_u16.to_le_bytes()); // AXISMODE
    push_p2(&mut buf, 0.0, 0.25); // AXISUNIT
    push_f64(&mut buf, 0.1); // SKETCHINC
    push_f64(&mut buf, 0.0); // FILLETRAD
    assert_eq!(buf.len(), 0x202);

    // 1. LINE
    buf.extend_from_slice(&1_i16.to_le_bytes());
    buf.extend_from_slice(&1_i16.to_le_bytes());
    push_p2(&mut buf, 1.0, 2.0);
    push_p2(&mut buf, 4.0, 6.0);
    // 2. Erased POINT
    buf.extend_from_slice(&(-2_i16).to_le_bytes());
    buf.extend_from_slice(&1_i16.to_le_bytes());
    push_p2(&mut buf, 2.0, 3.0);
    // 3. TEXT (with oblique angle before text string in R1.4)
    buf.extend_from_slice(&7_i16.to_le_bytes());
    buf.extend_from_slice(&1_i16.to_le_bytes());
    push_p2(&mut buf, 0.0, 1.0);
    push_f64(&mut buf, 0.5);
    push_f64(&mut buf, 0.1);
    push_tv(&mut buf, "HELLO");
    // 4. ENDREP
    buf.extend_from_slice(&6_i16.to_le_bytes());
    buf.extend_from_slice(&1_i16.to_le_bytes());
    buf.extend_from_slice(&3_u16.to_le_bytes());
    buf.extend_from_slice(&2_u16.to_le_bytes());
    push_f64(&mut buf, 1.5);
    push_f64(&mut buf, 2.5);

    let dwg_size = u32::try_from(buf.len()).unwrap();
    buf[dwg_size_off..dwg_size_off + 4].copy_from_slice(&dwg_size.to_le_bytes());
    buf
}

pub(crate) fn build_synthetic_ac1009(corrupt_one_entity: bool) -> Vec<u8> {
    let mut buf = vec![0_u8; LEGACY_HEADER_VARS_OFFSET];
    buf[0..6].copy_from_slice(b"AC1009");
    buf[0x0C] = 0x01;
    buf[0x0D..0x0F].copy_from_slice(&3_u16.to_le_bytes());
    buf[0x0F..0x11].copy_from_slice(&5_u16.to_le_bytes());
    buf[0x11..0x13].copy_from_slice(&205_u16.to_le_bytes());

    // Header vars: fill up to 205 vars using exact fixed sizes.
    push_p3(&mut buf, 0.0, 0.0, 0.0); // INSBASE
    buf.extend_from_slice(&1_u16.to_le_bytes()); // PLINEGEN
    push_p3(&mut buf, 0.0, 0.0, 0.0); // EXTMIN
    push_p3(&mut buf, 100.0, 50.0, 0.0); // EXTMAX
    push_p2(&mut buf, 0.0, 0.0); // LIMMIN
    push_p2(&mut buf, 120.0, 90.0); // LIMMAX
    push_p3(&mut buf, 50.0, 25.0, 0.0); // VIEWCTR
    push_f64(&mut buf, 40.0); // VIEWSIZE
    buf.extend_from_slice(&0_u16.to_le_bytes()); // SNAPMODE
    push_p2(&mut buf, 1.0, 1.0); // SNAPUNIT
    push_p2(&mut buf, 0.0, 0.0); // SNAPBASE
    push_f64(&mut buf, 0.0); // SNAPANG
    buf.extend_from_slice(&0_u16.to_le_bytes()); // SNAPSTYLE
    buf.extend_from_slice(&0_u16.to_le_bytes()); // SNAPISOPAIR
    buf.extend_from_slice(&1_u16.to_le_bytes()); // GRIDMODE
    push_p2(&mut buf, 5.0, 5.0); // GRIDUNIT
    buf.extend_from_slice(&0_u16.to_le_bytes()); // ORTHOMODE
    buf.extend_from_slice(&1_u16.to_le_bytes()); // REGENMODE
    buf.extend_from_slice(&1_u16.to_le_bytes()); // FILLMODE
    buf.extend_from_slice(&0_u16.to_le_bytes()); // QTEXTMODE
    buf.extend_from_slice(&2_u16.to_le_bytes()); // DRAGMODE
    push_f64(&mut buf, 1.0); // LTSCALE
    push_f64(&mut buf, 2.5); // TEXTSIZE
    push_f64(&mut buf, 0.0); // TRACEWID
    buf.extend_from_slice(&0_i16.to_le_bytes()); // CLAYER
    buf.extend_from_slice(&0_u32.to_le_bytes()); // old_cecolor_lo
    buf.extend_from_slice(&0_u32.to_le_bytes()); // old_cecolor_hi
    buf.extend_from_slice(&0_u16.to_le_bytes()); // unk
    buf.extend_from_slice(&1_u16.to_le_bytes()); // PSLTSCALE
    buf.extend_from_slice(&3020_u16.to_le_bytes()); // TREEDEPTH
    buf.extend_from_slice(&0_u16.to_le_bytes()); // unk
    push_f64(&mut buf, 1.5); // aspect_ratio
    buf.extend_from_slice(&2_u16.to_le_bytes()); // LUNITS
    buf.extend_from_slice(&4_u16.to_le_bytes()); // LUPREC
    buf.extend_from_slice(&0_u16.to_le_bytes()); // AXISMODE
    push_p2(&mut buf, 0.0, 0.0); // AXISUNIT
    push_f64(&mut buf, 0.1); // SKETCHINC
    push_f64(&mut buf, 0.0); // FILLETRAD
    buf.extend_from_slice(&0_u16.to_le_bytes()); // AUNITS
    buf.extend_from_slice(&0_u16.to_le_bytes()); // AUPREC
    buf.extend_from_slice(&0_i16.to_le_bytes()); // TEXTSTYLE
    buf.extend_from_slice(&0_u16.to_le_bytes()); // OSMODE
    buf.extend_from_slice(&1_u16.to_le_bytes()); // ATTMODE
    push_fixed(&mut buf, "acad", 15); // MENU
    for _ in 0..10 {
        push_f64(&mut buf, 1.0); // DIMSCALE..DIMTSZ
    }
    buf.extend_from_slice(&[0_u8; 7]); // DIMTOL..DIMTAD
    buf.push(0); // LIMCHECK
    buf.extend_from_slice(&[0_u8; 46]); // MENUEXT
    push_f64(&mut buf, 0.0); // ELEVATION
    push_f64(&mut buf, 0.0); // THICKNESS
    push_p3(&mut buf, 0.0, 0.0, 1.0); // VIEWDIR
    buf.extend_from_slice(&[0_u8; 6 * 24]); // vpoint axes
    buf.extend_from_slice(&0_u16.to_le_bytes()); // flag_3d
    buf.extend_from_slice(&1_u16.to_le_bytes()); // BLIPMODE
    buf.push(0); // DIMZIN
    push_f64(&mut buf, 0.0); // DIMRND
    push_f64(&mut buf, 0.0); // DIMDLE
    push_fixed(&mut buf, "", 33); // DIMBLK
    buf.extend_from_slice(&100_u16.to_le_bytes()); // circle_zoom
    buf.extend_from_slice(&0_u16.to_le_bytes()); // COORDS
    buf.extend_from_slice(&256_u16.to_le_bytes()); // CECOLOR
    buf.extend_from_slice(&32767_i16.to_le_bytes()); // CELTYPE
    buf.extend_from_slice(&[0_u8; 32]); // TD*
    buf.extend_from_slice(&1_u16.to_le_bytes()); // USRTIMER
    buf.extend_from_slice(&1_u16.to_le_bytes()); // FASTZOOM
    buf.extend_from_slice(&0_u16.to_le_bytes()); // SKPOLY
    buf.extend_from_slice(&[0_u8; 14]); // save timestamp
    push_f64(&mut buf, 0.0); // ANGBASE
    buf.extend_from_slice(&0_u16.to_le_bytes()); // ANGDIR
    buf.extend_from_slice(&0_u16.to_le_bytes()); // PDMODE
    push_f64(&mut buf, 0.0); // PDSIZE
    push_f64(&mut buf, 0.0); // PLINEWID
    buf.extend_from_slice(&[0_u8; 10]); // USERI1..5
    buf.extend_from_slice(&[0_u8; 40]); // USERR1..5
    buf.extend_from_slice(&[0_u8; 4]); // DIMALT..DIMSHO
    push_fixed(&mut buf, "", 16); // DIMPOST
    push_fixed(&mut buf, "", 16); // DIMAPOST
    push_f64(&mut buf, 25.4); // DIMALTF
    push_f64(&mut buf, 1.0); // DIMLFAC
    buf.extend_from_slice(&8_u16.to_le_bytes()); // SPLINESEGS
    buf.extend_from_slice(&0_u16.to_le_bytes()); // SPLFRAME
    buf.extend_from_slice(&1_u16.to_le_bytes()); // ATTREQ
    buf.extend_from_slice(&0_u16.to_le_bytes()); // ATTDIA
    push_f64(&mut buf, 0.0); // CHAMFERA
    push_f64(&mut buf, 0.0); // CHAMFERB
    buf.extend_from_slice(&0_u16.to_le_bytes()); // MIRRTEXT
    let ucs_loc_off = buf.len();
    buf.extend_from_slice(&[0_u8; 10]); // UCS locator
    buf.extend_from_slice(&30_u16.to_le_bytes()); // codepage
    push_p3(&mut buf, 0.0, 0.0, 0.0); // UCSORG
    push_p3(&mut buf, 1.0, 0.0, 0.0); // UCSXDIR
    push_p3(&mut buf, 0.0, 1.0, 0.0); // UCSYDIR
    push_p3(&mut buf, 0.0, 0.0, 0.0); // TARGET
    push_f64(&mut buf, 50.0); // LENSLENGTH
    push_f64(&mut buf, 0.0); // VIEWTWIST
    push_f64(&mut buf, 0.0); // FRONTZ
    push_f64(&mut buf, 0.0); // BACKZ
    buf.extend_from_slice(&0_u16.to_le_bytes()); // VIEWMODE
    buf.push(0); // DIMTOFL
    push_fixed(&mut buf, "", 33); // DIMBLK1
    push_fixed(&mut buf, "", 33); // DIMBLK2
    buf.push(0); // DIMSAH
    buf.push(0); // DIMTIX
    buf.push(0); // DIMSOXD
    push_f64(&mut buf, 0.0); // DIMTVP
    push_fixed(&mut buf, "", 33); // unknown string
    buf.extend_from_slice(&1_u16.to_le_bytes()); // HANDLING
    buf.extend_from_slice(&0x100_u64.to_be_bytes()); // HANDSEED
    for _ in 0..5 {
        buf.extend_from_slice(&6_u16.to_le_bytes()); // SURFU..SURFTAB2
    }
    let vport_loc_off = buf.len();
    buf.extend_from_slice(&[0_u8; 10]); // VPORT locator
    buf.extend_from_slice(&0_u16.to_le_bytes()); // FLATLAND
    buf.extend_from_slice(&6_u16.to_le_bytes()); // SPLINETYPE
    buf.extend_from_slice(&1_u16.to_le_bytes()); // UCSICON
    buf.extend_from_slice(&(-1_i16).to_le_bytes()); // UCSNAME
    let appid_loc_off = buf.len();
    buf.extend_from_slice(&[0_u8; 10]); // APPID locator
    buf.extend_from_slice(&1_u16.to_le_bytes()); // WORLDVIEW
    buf.extend_from_slice(&[0_u8; 4]); // unk
    let dimstyle_loc_off = buf.len();
    buf.extend_from_slice(&[0_u8; 10]); // DIMSTYLE locator
    buf.extend_from_slice(&[0_u8; 5]); // unk
    for _ in 0..3 {
        buf.extend_from_slice(&0_u16.to_le_bytes()); // DIMCLRD..T
    }
    buf.extend_from_slice(&3_u16.to_le_bytes()); // SHADEDGE
    buf.extend_from_slice(&70_u16.to_le_bytes()); // SHADEDIF
    buf.extend_from_slice(&0_u16.to_le_bytes()); // unk
    buf.extend_from_slice(&0_u16.to_le_bytes()); // UNITMODE
    for _ in 0..4 {
        push_f64(&mut buf, 1.0);
    }
    for _ in 0..4 {
        push_fixed(&mut buf, "", 32);
    }
    push_f64(&mut buf, 1.0); // DIMTFAC
    push_p3(&mut buf, 0.0, 0.0, 0.0); // PUCSORG
    push_p3(&mut buf, 1.0, 0.0, 0.0); // PUCSXDIR
    push_p3(&mut buf, 0.0, 1.0, 0.0); // PUCSYDIR
    buf.extend_from_slice(&(-1_i16).to_le_bytes()); // PUCSNAME
    buf.extend_from_slice(&1_u16.to_le_bytes()); // TILEMODE
    buf.extend_from_slice(&0_u16.to_le_bytes()); // PLIMCHECK
    buf.extend_from_slice(&0_u16.to_le_bytes()); // unk
    push_p3(&mut buf, 0.0, 0.0, 0.0); // PEXTMIN
    push_p3(&mut buf, 0.0, 0.0, 0.0); // PEXTMAX
    push_p2(&mut buf, 0.0, 0.0); // PLIMMIN
    push_p2(&mut buf, 12.0, 9.0); // PLIMMAX
    push_p3(&mut buf, 0.0, 0.0, 0.0); // PINSBASE
    let vx_loc_off = buf.len();
    buf.extend_from_slice(&[0_u8; 10]); // VX locator
    buf.extend_from_slice(&16_u16.to_le_bytes()); // MAXACTVP
    push_f64(&mut buf, 0.09); // DIMGAP
    push_f64(&mut buf, 0.0); // PELEVATION
    buf.extend_from_slice(&0_u16.to_le_bytes()); // VISRETAIN

    // Header CRC-16 and ENTITIES begin sentinel.
    push_crc16(&mut buf, 0);
    buf.extend_from_slice(&LegacySentinel::EntitiesBegin.bytes());
    let ent_start = buf.len();

    // Entity 1: VIEWPORT at ent_start (referenced by VX[1]).
    let vp_offset = u32::try_from(buf.len()).unwrap();
    let mut vp_body = Vec::new();
    vp_body.extend_from_slice(&0_i16.to_le_bytes()); // layer
    vp_body.extend_from_slice(&0_u16.to_le_bytes()); // opts
    vp_body.push(0x06); // extra: EED + viewport
    let eed = [
        0x01, 0x00, 0x00, 0x00, 0x04, b'T', b'E', b'S', b'T', 0x46, 0x07, 0x00,
    ];
    vp_body.extend_from_slice(&u16::try_from(eed.len()).unwrap().to_le_bytes());
    vp_body.extend_from_slice(&eed);
    vp_body.extend_from_slice(&1_i16.to_le_bytes()); // viewport index
    push_p3(&mut vp_body, 10.0, 5.0, 0.0);
    push_f64(&mut vp_body, 20.0);
    push_f64(&mut vp_body, 10.0);
    vp_body.extend_from_slice(&1_u16.to_le_bytes()); // id
    buf.extend_from_slice(&frame_r11_entity(24, 0x40, &vp_body));

    // Entity 2: optional malformed record to confirm per-record isolation.
    if corrupt_one_entity {
        let mut bad_body = Vec::new();
        bad_body.extend_from_slice(&0_i16.to_le_bytes());
        bad_body.extend_from_slice(&0_u16.to_le_bytes());
        bad_body.push(0xFF); // invalid short payload for LINE
        buf.extend_from_slice(&frame_r11_entity(1, 0x00, &bad_body));
    }

    // Entity 3: 3D LINE.
    let mut line_body = Vec::new();
    line_body.extend_from_slice(&0_i16.to_le_bytes());
    line_body.extend_from_slice(&0_u16.to_le_bytes());
    push_p3(&mut line_body, 1.0, 2.0, 3.0);
    push_p3(&mut line_body, 4.0, 5.0, 6.0);
    buf.extend_from_slice(&frame_r11_entity(1, 0x00, &line_body));

    // Entity 4: INSERT (2x3 array) + ATTRIB + SEQEND.
    let mut ins_body = Vec::new();
    ins_body.extend_from_slice(&0_i16.to_le_bytes());
    ins_body.extend_from_slice(&0x00F0_u16.to_le_bytes()); // cols, rows, col/row spacing
    ins_body.extend_from_slice(&0_i16.to_le_bytes()); // block_index 0 (*D0)
    push_p2(&mut ins_body, 5.0, 6.0);
    ins_body.extend_from_slice(&2_u16.to_le_bytes()); // num_cols
    ins_body.extend_from_slice(&3_u16.to_le_bytes()); // num_rows
    push_f64(&mut ins_body, 10.0);
    push_f64(&mut ins_body, 20.0);
    buf.extend_from_slice(&frame_r11_entity(14, 0x80, &ins_body));

    // Entity 5: POLYLINE 2D (plinegen 0x80) + 1 VERTEX + SEQEND.
    let mut pl_body = Vec::new();
    pl_body.extend_from_slice(&0_i16.to_le_bytes());
    pl_body.extend_from_slice(&0x0001_u16.to_le_bytes()); // has flag
    pl_body.push(0x80);
    buf.extend_from_slice(&frame_r11_entity(19, 0x80, &pl_body));

    let mut vx_ent_body = Vec::new();
    vx_ent_body.extend_from_slice(&0_i16.to_le_bytes());
    vx_ent_body.extend_from_slice(&0x000C_u16.to_le_bytes()); // bulge + flag
    push_p2(&mut vx_ent_body, 2.0, 3.0);
    push_f64(&mut vx_ent_body, 0.5);
    vx_ent_body.push(0x20); // 3d vertex flag
    buf.extend_from_slice(&frame_r11_entity(20, 0x00, &vx_ent_body));

    // Entity 6: ALIGNED DIMENSION referencing dimstyle 0 and block 0.
    let mut dim_body = Vec::new();
    dim_body.extend_from_slice(&0_i16.to_le_bytes());
    dim_body.extend_from_slice(&0x801E_u16.to_le_bytes()); // flag, text, pt13, pt14, dimstyle
    dim_body.extend_from_slice(&0_i16.to_le_bytes()); // block 0
    push_p3(&mut dim_body, 10.0, 10.0, 0.0);
    push_p2(&mut dim_body, 5.0, 10.0);
    dim_body.push(0x01); // aligned
    push_tv(&mut dim_body, "<>");
    push_p3(&mut dim_body, 0.0, 0.0, 0.0);
    push_p3(&mut dim_body, 10.0, 0.0, 0.0);
    dim_body.extend_from_slice(&0_i16.to_le_bytes()); // dimstyle 0
    buf.extend_from_slice(&frame_r11_entity(23, 0x00, &dim_body));

    // Entity 7: Erased CIRCLE.
    let mut circ_body = Vec::new();
    circ_body.extend_from_slice(&0_i16.to_le_bytes());
    circ_body.extend_from_slice(&0_u16.to_le_bytes());
    push_p2(&mut circ_body, 0.0, 0.0);
    push_f64(&mut circ_body, 5.0);
    buf.extend_from_slice(&frame_r11_entity(3 | 0x80, 0x00, &circ_body));

    let ent_end = buf.len();
    buf.extend_from_slice(&LegacySentinel::EntitiesEnd.bytes());

    // BLOCK table (1 live anonymous *D + 1 erased block + 45-byte displaced gap before LAYER).
    let mut blk0_pay = Vec::new();
    blk0_pay.extend_from_slice(&0x4000_0000_u32.to_le_bytes());
    blk0_pay.extend_from_slice(&0_i16.to_le_bytes());
    blk0_pay.extend_from_slice(&(-1_i16).to_le_bytes());
    let blk0 = build_r11_table_record(0x41, "*D", &blk0_pay);
    let blk1 = build_r11_table_record(0x80, "DELETED", &blk0_pay);
    let blk_sz = blk0.len();
    buf.extend_from_slice(&LegacySentinel::BlockBegin.bytes());
    let blk_addr = buf.len();
    buf.extend_from_slice(&blk0);
    buf.extend_from_slice(&blk1);
    buf.extend_from_slice(&LegacySentinel::BlockEnd.bytes());
    buf.extend(std::iter::repeat_n(0_u8, 45)); // slack gap verifying independent locator addressing

    // LAYER table (1 live layer).
    let mut lay_pay = Vec::new();
    lay_pay.extend_from_slice(&7_i16.to_le_bytes());
    lay_pay.extend_from_slice(&0_i16.to_le_bytes());
    let lay0 = build_r11_table_record(0x00, "0", &lay_pay);
    let lay_sz = lay0.len();
    buf.extend_from_slice(&LegacySentinel::LayerBegin.bytes());
    let lay_addr = buf.len();
    buf.extend_from_slice(&lay0);
    buf.extend_from_slice(&LegacySentinel::LayerEnd.bytes());

    // STYLE table (1 live style).
    let mut sty_pay = Vec::new();
    push_f64(&mut sty_pay, 0.0);
    push_f64(&mut sty_pay, 1.0);
    push_f64(&mut sty_pay, 0.0);
    sty_pay.push(0);
    push_f64(&mut sty_pay, 0.25);
    push_fixed(&mut sty_pay, "txt", 64);
    push_fixed(&mut sty_pay, "", 64);
    let sty0 = build_r11_table_record(0x00, "STANDARD", &sty_pay);
    let sty_sz = sty0.len();
    buf.extend_from_slice(&LegacySentinel::StyleBegin.bytes());
    let sty_addr = buf.len();
    buf.extend_from_slice(&sty0);
    buf.extend_from_slice(&LegacySentinel::StyleEnd.bytes());

    // LTYPE table (1 live linetype).
    let mut lt_pay = Vec::new();
    push_fixed(&mut lt_pay, "Solid", 48);
    lt_pay.push(b'A');
    lt_pay.push(0);
    push_f64(&mut lt_pay, 0.0);
    for _ in 0..12 {
        push_f64(&mut lt_pay, 0.0);
    }
    let lt0 = build_r11_table_record(0x00, "CONTINUOUS", &lt_pay);
    let lt_sz = lt0.len();
    buf.extend_from_slice(&LegacySentinel::LtypeBegin.bytes());
    let lt_addr = buf.len();
    buf.extend_from_slice(&lt0);
    buf.extend_from_slice(&LegacySentinel::LtypeEnd.bytes());

    // VIEW table (1 live view with LENSLENGTH at body offset 82 and flag_3d at 114).
    let mut view_pay = Vec::new();
    push_f64(&mut view_pay, 100.0);
    push_p2(&mut view_pay, 50.0, 25.0);
    push_f64(&mut view_pay, 160.0);
    push_p3(&mut view_pay, 0.0, 0.0, 1.0);
    push_p3(&mut view_pay, 0.0, 0.0, 0.0);
    view_pay.extend_from_slice(&0_u16.to_le_bytes());
    push_f64(&mut view_pay, 50.0); // LENSLENGTH at offset 82
    push_f64(&mut view_pay, 0.0);
    push_f64(&mut view_pay, 0.0);
    push_f64(&mut view_pay, 0.0);
    view_pay.extend_from_slice(&0_u16.to_le_bytes()); // flag_3d at offset 114
    let view0 = build_r11_table_record(0x00, "PLAN", &view_pay);
    let view_sz = view0.len();
    buf.extend_from_slice(&LegacySentinel::ViewBegin.bytes());
    let view_addr = buf.len();
    buf.extend_from_slice(&view0);
    buf.extend_from_slice(&LegacySentinel::ViewEnd.bytes());

    // Empty UCS table.
    buf.extend_from_slice(&LegacySentinel::UcsBegin.bytes());
    let ucs_addr = buf.len();
    buf.extend_from_slice(&LegacySentinel::UcsEnd.bytes());

    // Empty VPORT table.
    buf.extend_from_slice(&LegacySentinel::VportBegin.bytes());
    let vport_addr = buf.len();
    buf.extend_from_slice(&LegacySentinel::VportEnd.bytes());

    // APPID table (1 entry).
    let app0 = build_r11_table_record(0x40, "TEST", &[]);
    let app_sz = app0.len();
    buf.extend_from_slice(&LegacySentinel::AppIdBegin.bytes());
    let app_addr = buf.len();
    buf.extend_from_slice(&app0);
    buf.extend_from_slice(&LegacySentinel::AppIdEnd.bytes());

    // Empty DIMSTYLE table.
    buf.extend_from_slice(&LegacySentinel::DimStyleBegin.bytes());
    let ds_addr = buf.len();
    buf.extend_from_slice(&LegacySentinel::DimStyleEnd.bytes());

    // VX table (1 entry referencing the VIEWPORT entity offset).
    let mut vx_pay = Vec::new();
    vx_pay.extend_from_slice(&vp_offset.to_le_bytes());
    vx_pay.extend_from_slice(&0_i16.to_le_bytes());
    let vx0 = build_r11_table_record(0x41, "1", &vx_pay);
    let vx_sz = vx0.len();
    buf.extend_from_slice(&LegacySentinel::VxBegin.bytes());
    let vx_addr = buf.len();
    buf.extend_from_slice(&vx0);
    buf.extend_from_slice(&LegacySentinel::VxEnd.bytes());

    // BLOCKS entities section with numbered anonymous block "*D7".
    buf.extend_from_slice(&LegacySentinel::BlockEntitiesBegin.bytes());
    let blk_ent_start = buf.len();
    let mut b_body = Vec::new();
    b_body.extend_from_slice(&0_i16.to_le_bytes());
    b_body.extend_from_slice(&0x0004_u16.to_le_bytes()); // has name
    push_p2(&mut b_body, 0.0, 0.0);
    push_tv(&mut b_body, "*D7");
    buf.extend_from_slice(&frame_r11_entity(12, 0x00, &b_body));
    let mut eb_body = Vec::new();
    eb_body.extend_from_slice(&0_i16.to_le_bytes());
    eb_body.extend_from_slice(&0_u16.to_le_bytes());
    buf.extend_from_slice(&frame_r11_entity(13, 0x00, &eb_body));
    let blk_ent_end = buf.len();
    buf.extend_from_slice(&LegacySentinel::BlockEntitiesEnd.bytes());
    let blk_ent_size = (blk_ent_end - blk_ent_start) | 0x4000_0000;

    // Empty EXTRAS section.
    let ext_start = buf.len();
    let ext_size_raw = 0x8000_0000_u32;

    // Patch section pointers and table locators.
    buf[0x14..0x18].copy_from_slice(&u32::try_from(ent_start).unwrap().to_le_bytes());
    buf[0x18..0x1C].copy_from_slice(&u32::try_from(ent_end).unwrap().to_le_bytes());
    buf[0x1C..0x20].copy_from_slice(&u32::try_from(blk_ent_start).unwrap().to_le_bytes());
    buf[0x20..0x24].copy_from_slice(&u32::try_from(blk_ent_size).unwrap().to_le_bytes());
    buf[0x24..0x28].copy_from_slice(&u32::try_from(ext_start).unwrap().to_le_bytes());
    buf[0x28..0x2C].copy_from_slice(&ext_size_raw.to_le_bytes());

    write_table_loc(&mut buf, LEGACY_TABLE_DIR_OFFSET, blk_sz, 2, blk_addr);
    write_table_loc(&mut buf, LEGACY_TABLE_DIR_OFFSET + 10, lay_sz, 1, lay_addr);
    write_table_loc(&mut buf, LEGACY_TABLE_DIR_OFFSET + 20, sty_sz, 1, sty_addr);
    write_table_loc(&mut buf, LEGACY_TABLE_DIR_OFFSET + 30, lt_sz, 1, lt_addr);
    write_table_loc(
        &mut buf,
        LEGACY_TABLE_DIR_OFFSET + 40,
        view_sz,
        1,
        view_addr,
    );
    write_table_loc(&mut buf, ucs_loc_off, 109, 0, ucs_addr);
    write_table_loc(&mut buf, vport_loc_off, 253, 0, vport_addr);
    write_table_loc(&mut buf, appid_loc_off, app_sz, 1, app_addr);
    write_table_loc(&mut buf, dimstyle_loc_off, 324, 0, ds_addr);
    write_table_loc(&mut buf, vx_loc_off, vx_sz, 1, vx_addr);

    // Recompute header CRC-16 now that locators and section pointers are patched.
    let hdr_crc_off = ent_start - 18;
    let crc = legacy_crc16(&buf[..hdr_crc_off]);
    buf[hdr_crc_off..hdr_crc_off + 2].copy_from_slice(&crc.to_le_bytes());

    // Append matching AUXHEADER.
    let aux_pos = buf.len();
    buf.extend_from_slice(&LegacySentinel::AuxHeaderBegin.bytes());
    let aux_body_start = buf.len();
    buf.extend_from_slice(&16_u16.to_le_bytes());
    buf.extend_from_slice(&0_u16.to_le_bytes()); // size placeholder
    buf.extend_from_slice(&u32::try_from(ent_start).unwrap().to_le_bytes());
    buf.extend_from_slice(&u32::try_from(ent_end).unwrap().to_le_bytes());
    buf.extend_from_slice(&u32::try_from(blk_ent_start).unwrap().to_le_bytes());
    buf.extend_from_slice(&u32::try_from(ext_start).unwrap().to_le_bytes());
    buf.extend_from_slice(&1_u16.to_le_bytes());
    buf.extend_from_slice(&0x100_u64.to_be_bytes());
    buf.extend_from_slice(&10_u16.to_le_bytes());
    let checks = [
        (1_u16, blk_sz, 2_i16, blk_addr),
        (2, lay_sz, 1, lay_addr),
        (3, sty_sz, 1, sty_addr),
        (5, lt_sz, 1, lt_addr),
        (6, view_sz, 1, view_addr),
        (7, 109, 0, ucs_addr),
        (8, 253, 0, vport_addr),
        (9, app_sz, 1, app_addr),
        (10, 324, 0, ds_addr),
        (11, vx_sz, 1, vx_addr),
    ];
    for (id, sz, cnt, addr) in checks {
        buf.extend_from_slice(&id.to_le_bytes());
        buf.extend_from_slice(&u16::try_from(sz).unwrap().to_le_bytes());
        buf.extend_from_slice(&cnt.to_le_bytes());
        buf.extend_from_slice(&u32::try_from(addr).unwrap().to_le_bytes());
    }
    buf.extend_from_slice(&u32::try_from(aux_pos).unwrap().to_le_bytes());
    let aux_size = u16::try_from((buf.len() - aux_body_start) + 2).unwrap();
    buf[aux_body_start + 2..aux_body_start + 4].copy_from_slice(&aux_size.to_le_bytes());
    push_crc16(&mut buf, aux_body_start);
    buf.extend_from_slice(&LegacySentinel::AuxHeaderEnd.bytes());

    assert_eq!(
        u32::try_from(blk_ent_end - blk_ent_start).unwrap(),
        u32::try_from(blk_ent_size).unwrap() & SECTION_SIZE_MASK
    );
    buf
}

#[test]
fn parses_synthetic_ac140_header_and_entities() {
    let bytes = build_synthetic_ac140();
    let view = View::over_retained(&bytes);
    assert_eq!(probe_version(view), Some(LegacyVersion::Ac140));
    let work = WorkBudget::new(10_000);
    let doc = parse_legacy(view, &work).expect("parse AC1.40");
    assert_eq!(doc.header.version, LegacyVersion::Ac140);
    assert_eq!(doc.entities.len(), 4);
    assert!(doc.warnings.is_empty());
    assert!(matches!(
        &doc.entities[0].kind,
        LegacyEntityKind::Line { start, end, .. }
            if *start == [1.0, 2.0, 0.0] && *end == [4.0, 6.0, 0.0]
    ));
    assert!(doc.entities[1].common.erased);
    assert!(matches!(
        &doc.entities[2].kind,
        LegacyEntityKind::Text { text, oblique_angle, .. }
            if text == "HELLO" && (*oblique_angle - 0.1).abs() < 1e-12
    ));
    assert!(matches!(
        &doc.entities[3].kind,
        LegacyEntityKind::EndRep {
            cols: 3,
            rows: 2,
            ..
        }
    ));
}

#[test]
fn parses_synthetic_ac1009_tables_entities_eed_and_aux_header() {
    let bytes = build_synthetic_ac1009(false);
    let view = View::over_retained(&bytes);
    assert_eq!(probe_version(view), Some(LegacyVersion::Ac1009));
    let work = WorkBudget::new(50_000);
    let doc = parse_legacy(view, &work).expect("parse AC1009");
    assert!(doc.warnings.is_empty(), "warnings: {:?}", doc.warnings);
    assert_eq!(doc.header_crc_ok, Some(true));
    assert_eq!(doc.entities_sentinel_ok, Some(true));

    let parsed_hdr = super::header::parse_header(view, LegacyVersion::Ac1009).expect("header");
    let mut aux_warnings = Vec::new();
    let aux = super::header::parse_aux_header(
        view,
        &parsed_hdr.header,
        &parsed_hdr.table_locators,
        &mut aux_warnings,
    )
    .expect("aux header");
    assert!(aux.crc_ok && aux.end_sentinel_ok && aux.table_checks_ok);
    assert!(aux_warnings.is_empty(), "aux warnings: {aux_warnings:?}");

    // Anonymous block "*D" resolves to "*D7" from its BLOCK entity.
    assert_eq!(
        doc.resolved_block_names.get(&0).map(String::as_str),
        Some("*D7")
    );
    assert!(doc.tables.blocks[1].common.erased);

    // VIEW LENSLENGTH verified at body offset 82.
    assert_eq!(doc.tables.views[0].lens_length, Some(50.0));
    assert_eq!(doc.tables.views[0].flag_3d, Some(0));

    // VX links directly to the VIEWPORT entity offset.
    assert_eq!(
        doc.tables.vxs[0].vport_entity_address,
        doc.entities[0].common.offset
    );

    assert_eq!(doc.entities.len(), 7);
    assert_eq!(
        doc.entities[0].common.section,
        LegacyEntitySection::Entities
    );
    assert!(matches!(
        doc.entities[0].kind,
        LegacyEntityKind::Viewport { id: 1, .. }
    ));
    let eed = doc.entities[0].common.eed.as_ref().expect("eed");
    assert!(!eed.truncated);
    assert_eq!(eed.items.len(), 3);
    assert!(matches!(eed.items[0], LegacyEedItem::AppIdIndex(0)));
    assert!(matches!(&eed.items[1], LegacyEedItem::String(s) if s == "TEST"));
    assert!(matches!(eed.items[2], LegacyEedItem::Int16(7)));

    assert!(matches!(
        &doc.entities[1].kind,
        LegacyEntityKind::Line { start, end, .. }
            if *start == [1.0, 2.0, 3.0] && *end == [4.0, 5.0, 6.0]
    ));
    assert!(matches!(
        &doc.entities[2].kind,
        LegacyEntityKind::Insert {
            num_cols: 2,
            num_rows: 3,
            has_attribs: true,
            ..
        }
    ));
    assert!(matches!(
        &doc.entities[3].kind,
        LegacyEntityKind::Polyline {
            kind: LegacyPolylineKind::Polyline2d,
            flags: 0x80,
            ..
        }
    ));
    assert!(matches!(
        &doc.entities[4].kind,
        LegacyEntityKind::Vertex { kind: LegacyVertexKind::Vertex3d, bulge, .. }
            if (*bulge - 0.5).abs() < 1e-12
    ));
    assert!(matches!(
        &doc.entities[5].kind,
        LegacyEntityKind::Dimension {
            kind: LegacyDimensionKind::Aligned,
            dimstyle_index: Some(0),
            ..
        }
    ));
    assert!(doc.entities[6].common.erased);
}

#[test]
fn malformed_entity_costs_only_itself() {
    let bytes = build_synthetic_ac1009(true);
    let view = View::over_retained(&bytes);
    let work = WorkBudget::new(50_000);
    let doc = parse_legacy(view, &work).expect("parse AC1009 with corrupt entity");
    assert_eq!(doc.entities.len(), 8);
    assert!(matches!(
        doc.entities[1].kind,
        LegacyEntityKind::Unknown { entity_type: 1, .. }
    ));
    assert!(matches!(
        doc.entities[2].kind,
        LegacyEntityKind::Line { .. }
    ));
    assert!(!doc.warnings.is_empty());
}

#[test]
fn rejects_non_legacy_ascii_prefix_and_handles_truncated_eed() {
    assert_eq!(
        probe_version(View::over_retained(b"AC1009 plain text file")),
        None
    );
    let eed = parse_eed(&[0x00, 0x10, b'A', b'B']);
    assert!(eed.truncated);
    assert!(eed.items.is_empty());
}

#[test]
fn converts_ac1009_into_shared_database_with_resolved_handles() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use crate::legacy::to_model::into_database;
    use crate::model::ObjectPayload;
    use crate::record::CommonData;
    use crate::structure::blocks::MinsertData;

    let bytes = build_synthetic_ac1009(false);
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default()).unwrap();
    let work = WorkBudget::new(50_000);
    let doc = parse_legacy(root, &work).expect("parse AC1009");
    let mut losses = Vec::new();
    let (db, stats) = into_database(&ctx, &doc, &mut losses).expect("into_database");

    assert_eq!(stats.erased_table_records, 1);
    assert_eq!(stats.erased_entities, 1);
    assert_eq!(stats.eed_records, 1);
    assert_eq!(stats.viewport_entities, 1);
    assert_eq!(db.refs.dangling_handles, 0);
    assert_eq!(db.refs.owner_cycles, 0);
    assert_eq!(db.refs.duplicate_handles, 0);
    assert_eq!(db.blocks.len(), 3); // *Model_Space, *Paper_Space, *D7 (erased slot 1 skipped)
    assert_eq!(db.views.len(), 1);
    if let ObjectPayload::View(vw) = &db.objects[db.views[0].index()].payload {
        assert_eq!(vw.lens_length, 50.0);
    } else {
        panic!("expected View payload");
    }

    let appid_handle = db.objects[db.appids[0].index()].handle;
    let vp_rec = db
        .objects
        .iter()
        .find(|r| r.is_entity && r.type_code == 0x22)
        .expect("viewport entity");
    if let CommonData::Entity(ce) = &vp_rec.common {
        assert_eq!(ce.eed.len(), 1);
        assert_eq!(ce.eed[0].app_handle.value, appid_handle);
    } else {
        panic!("expected entity common data");
    }

    let insert_rec = db
        .objects
        .iter()
        .find(|r| r.is_entity && r.type_code == 0x08)
        .expect("minsert entity");
    let ObjectPayload::Slice(payload) = &insert_rec.payload else {
        panic!("expected slice payload");
    };
    let model = payload.downcast_ref::<MinsertData>().expect("MinsertData");
    assert_eq!(
        model.insert.block_header,
        db.objects[db.blocks[2].index()].handle
    );

    ctx.finish_session().unwrap();
}
