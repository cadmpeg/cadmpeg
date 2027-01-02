// SPDX-License-Identifier: Apache-2.0
//! Shared database reader for `AutoCAD` R13 through R2018+ `.dwg` drawings.
//!
//! Reads `AcDb:Template` (`MEASUREMENT`), `AcDb:Header`, `AcDb:Classes`,
//! `AcDb:Handles` (with R13–R2000 second-header fallback), and every framed
//! record in `AcDb:AcDbObjects` into [`DwgDatabase`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{
    index_from_u32, u64_from_index, ArenaClass, DecodeContext, View, WorkBudget,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};

use crate::bits::{BitError, BitReader};
use crate::checksum::crc16_dwg;
use crate::container::{read_logical_section, OpenedDocument};
use crate::dialect::DwgVersion;
use crate::dispatch;
use crate::ids::ObjectKey;
use crate::loss::DwgLossCode;
use crate::model::{DwgDatabase, HeaderVars, ObjectPayload, ObjectRecord};
use crate::record::{
    frame_object_record, open_string_stream, ClassEntry, CommonData, CommonObjectData,
};

const VARIABLE_BEGIN_SENTINEL: [u8; 16] = [
    0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33, 0x5F,
];

const VARIABLE_END_SENTINEL: [u8; 16] = [
    0x30, 0x84, 0xE0, 0xDC, 0x02, 0x21, 0xC7, 0x56, 0xA0, 0x83, 0x97, 0x47, 0xB1, 0x92, 0xCC, 0xA0,
];

const CLASS_BEGIN_SENTINEL: [u8; 16] = [
    0x8D, 0xA1, 0xC4, 0xB8, 0xC4, 0xA9, 0xF8, 0xC5, 0xC0, 0xDC, 0xF4, 0x5F, 0xE7, 0xCF, 0xB6, 0x8A,
];

const SECOND_HEADER_BEGIN_SENTINEL: [u8; 16] = [
    0xD4, 0x7B, 0x21, 0xCE, 0x28, 0x93, 0x9F, 0xBF, 0x53, 0x24, 0x40, 0x09, 0x12, 0x3C, 0xAA, 0x01,
];

/// Maximum number of class definitions admitted from `AcDb:Classes`.
// resource-cap: MAX_CLASSES = 2
const MAX_CLASSES: usize = 32_768;

/// Maximum number of handle-map entries admitted from `AcDb:Handles`.
// resource-cap: MAX_HANDLE_MAP_ENTRIES = 2
const MAX_HANDLE_MAP_ENTRIES: usize = 4_000_000;

/// Maximum `AcDb:Handles` page byte length admitted (R13–R2018+).
// resource-cap: MAX_HANDLE_PAGE_BYTES = 1
const MAX_HANDLE_PAGE_BYTES: usize = 2_050;

/// Result of reading the R13–R2018+ drawing database.
pub(crate) struct DatabaseRead {
    pub(crate) db: DwgDatabase,
    pub(crate) objects_loaded: bool,
    pub(crate) handle_crc_mismatches: usize,
}

/// Reads all core database sections of an opened unencrypted R13–R2018+ file.
pub(crate) fn read_database(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    opened: &OpenedDocument,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
    given_up: &mut Vec<GivenUpPart>,
) -> Result<DatabaseRead, CodecError> {
    let version = opened.header.version;
    let codepage = opened.header.codepage;
    let mut db = DwgDatabase::new(version, codepage);
    let mut handle_crc_mismatches = 0_usize;

    // 1. AcDb:Template (MEASUREMENT fallback for drawing units).
    if let Some(tpl) =
        read_logical_section(ctx, root, opened, "AcDb:Template", work, losses, given_up)?
    {
        if let Some(meas) = parse_template_measurement(tpl.window(), version) {
            db.header.measurement = Some(meas);
        }
    }

    // 2. AcDb:Classes.
    if let Some(cls_view) =
        read_logical_section(ctx, root, opened, "AcDb:Classes", work, losses, given_up)?
    {
        match parse_classes(
            cls_view.window(),
            version,
            opened.header.maintenance_version,
            codepage,
        ) {
            Ok((classes, replaced)) => {
                if replaced {
                    losses.push(DwgLossCode::TextReplaced.note(
                        "AcDb:Classes holds UTF-16 text with an unpaired surrogate, stated as U+FFFD",
                    ));
                }
                db.set_classes(classes);
            }
            Err(err) => {
                losses.push(
                    DwgLossCode::ClassesUnreadable
                        .note(format!("AcDb:Classes could not be parsed: {err}")),
                );
            }
        }
    }

    // 3. AcDb:Header.
    if let Some(hdr_view) =
        read_logical_section(ctx, root, opened, "AcDb:Header", work, losses, given_up)?
    {
        match parse_header(
            hdr_view.window(),
            version,
            opened.header.maintenance_version,
            codepage,
            db.header.measurement,
            losses,
        ) {
            Ok(vars) => db.header = vars,
            Err(err) => {
                losses.push(
                    DwgLossCode::HeaderUnreadable
                        .note(format!("AcDb:Header could not be parsed completely: {err}")),
                );
            }
        }
    }

    // 4. AcDb:Handles (with R13–R2000 second-header fallback if missing/empty).
    let mut handle_map = Vec::new();
    let mut loaded_handles = false;
    if let Some(hdl_view) =
        read_logical_section(ctx, root, opened, "AcDb:Handles", work, losses, given_up)?
    {
        match parse_handle_map(ctx, hdl_view.window(), version, codepage, work) {
            Ok((entries, mismatches)) => {
                handle_crc_mismatches = mismatches;
                if mismatches > 0 {
                    losses.push(DwgLossCode::ContainerNoncanonical.note(format!(
                        "AcDb:Handles reported {mismatches} page CRC-16 mismatch(es)"
                    )));
                }
                handle_map = entries;
                loaded_handles = !handle_map.is_empty();
            }
            Err(reason) => {
                losses.push(
                    DwgLossCode::HandleMapUnreadable
                        .note(format!("AcDb:Handles could not be parsed: {reason}")),
                );
            }
        }
    }

    if !loaded_handles && !version.is_at_least_r2004() {
        if let Some(fallback_view) = locate_second_header_handles(root, version, codepage) {
            if let Ok((entries, _)) =
                parse_handle_map(ctx, fallback_view.window(), version, codepage, work)
            {
                if !entries.is_empty() {
                    handle_map = entries;
                    loaded_handles = true;
                    db.used_second_header_fallback = true;
                    losses.push(DwgLossCode::HandleMapFallback.note(
                        "AcDb:Handles missing or unreadable; recovered map from second header",
                    ));
                }
            }
        }
    }

    db.handle_map_entries = handle_map.len();

    // 5. AcDb:AcDbObjects.
    let mut objects_loaded = false;
    if loaded_handles {
        if let Some(obj_view) = read_logical_section(
            ctx,
            root,
            opened,
            "AcDb:AcDbObjects",
            work,
            losses,
            given_up,
        )? {
            objects_loaded = true;
            let obj_bytes = obj_view.window();
            let mut seen_offsets =
                std::collections::HashSet::with_capacity(handle_map.len().min(1024));
            let mut duplicate_offsets = 0_usize;
            let mut replaced_records = 0_usize;
            for (map_handle, offset_i64) in handle_map {
                if !work.charge() {
                    losses.push(
                        DwgLossCode::BodyScanCapped
                            .note("AcDb:AcDbObjects walk reached its work bound"),
                    );
                    break;
                }
                let Ok(offset_usize) = usize::try_from(offset_i64) else {
                    db.malformed_records = db
                        .malformed_records
                        .checked_add(1)
                        .ok_or_else(|| CodecError::Malformed("malformed count overflow".into()))?;
                    continue;
                };
                if offset_usize >= obj_bytes.len() {
                    db.malformed_records = db
                        .malformed_records
                        .checked_add(1)
                        .ok_or_else(|| CodecError::Malformed("malformed count overflow".into()))?;
                    continue;
                }
                if !seen_offsets.insert(offset_usize) {
                    duplicate_offsets = duplicate_offsets.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("duplicate offset count overflow".into())
                    })?;
                    continue;
                }

                let framed = ctx.run_part(|| {
                    Ok(frame_object_record(
                        ctx,
                        obj_bytes,
                        offset_usize,
                        version,
                        codepage,
                        &db.classes,
                        &db.class_index,
                    ))
                })?;
                let mut rec = match framed {
                    Ok(Ok(rec)) => rec,
                    Ok(Err(_)) => {
                        db.malformed_records =
                            db.malformed_records.checked_add(1).ok_or_else(|| {
                                CodecError::Malformed("malformed count overflow".into())
                            })?;
                        let placeholder = ObjectRecord {
                            key: ObjectKey::Handle(map_handle),
                            handle: map_handle,
                            type_code: 0,
                            is_entity: false,
                            common: CommonData::Object(Box::new(CommonObjectData {
                                handle: map_handle,
                                ..CommonObjectData::default()
                            })),
                            payload: ObjectPayload::Malformed,
                            unconsumed_bits: 0,
                        };
                        db.push_object(ctx, placeholder)?;
                        continue;
                    }
                    Err(error) => {
                        let snippet_end = offset_usize
                            .checked_add(64)
                            .unwrap_or(obj_bytes.len())
                            .min(obj_bytes.len());
                        let snippet = obj_bytes.get(offset_usize..snippet_end).unwrap_or(&[]);
                        let part = Part::at(
                            "dwg",
                            "object-record",
                            u64_from_index(offset_usize),
                            snippet,
                            [ArenaClass::Model],
                        )
                        .named(format!("handle-0x{map_handle:x}"))
                        .digest_only();
                        given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                        db.malformed_records =
                            db.malformed_records.checked_add(1).ok_or_else(|| {
                                CodecError::Malformed("malformed count overflow".into())
                            })?;
                        continue;
                    }
                };

                let type_code = rec.type_code;
                let obj_handle = rec.common.handle();
                let is_entity = rec.is_entity;

                let (payload, unconsumed_bits) = if let Some(parser) =
                    dispatch::lookup(type_code, &rec.type_name)
                {
                    match ctx.run_part(|| Ok(parser(&mut rec)))? {
                        Ok(Ok(parsed)) => {
                            let cons = rec.finish();
                            let rem = if cons.is_clean() {
                                0
                            } else {
                                db.unconsumed_records =
                                    db.unconsumed_records.checked_add(1).ok_or_else(|| {
                                        CodecError::Malformed("unconsumed count overflow".into())
                                    })?;
                                let entry = db
                                    .unconsumed_types
                                    .entry(rec.type_name.clone())
                                    .or_insert(0);
                                if let Some(next) = entry.checked_add(1) {
                                    *entry = next;
                                }
                                cons.data
                                    .checked_add(cons.strings)
                                    .and_then(|v| v.checked_add(cons.handles))
                                    .ok_or_else(|| {
                                        CodecError::Malformed("unconsumed bits overflow".into())
                                    })?
                            };
                            (parsed, rem)
                        }
                        Ok(Err(_)) => {
                            db.malformed_records =
                                db.malformed_records.checked_add(1).ok_or_else(|| {
                                    CodecError::Malformed("malformed count overflow".into())
                                })?;
                            (ObjectPayload::Malformed, 0)
                        }
                        Err(error) => {
                            let snippet_end = offset_usize
                                .checked_add(64)
                                .unwrap_or(obj_bytes.len())
                                .min(obj_bytes.len());
                            let snippet = obj_bytes.get(offset_usize..snippet_end).unwrap_or(&[]);
                            let part = Part::at(
                                "dwg",
                                "object-record",
                                u64_from_index(offset_usize),
                                snippet,
                                [ArenaClass::Model],
                            )
                            .named(format!("handle-0x{map_handle:x}"))
                            .digest_only();
                            given_up.push(ctx.give_up_part(part, Cause::Unreadable, error)?);
                            db.malformed_records =
                                db.malformed_records.checked_add(1).ok_or_else(|| {
                                    CodecError::Malformed("malformed count overflow".into())
                                })?;
                            (ObjectPayload::Malformed, 0)
                        }
                    }
                } else {
                    let count = db.unparsed_types.entry(rec.type_name.clone()).or_insert(0);
                    *count = count.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("unparsed type count overflow".into())
                    })?;
                    (ObjectPayload::Unparsed, 0)
                };

                if rec.data.replaced_text()
                    || rec.strings.as_ref().is_some_and(BitReader::replaced_text)
                {
                    replaced_records = replaced_records.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("replaced text count overflow".into())
                    })?;
                }

                if let ObjectPayload::Slice(ref any) = payload {
                    let slice_bytes = dispatch::estimate_slice_bytes(any.as_ref())?;
                    if slice_bytes > 0 {
                        ctx.retain_bytes(slice_bytes, "dwg slice payload")?;
                    }
                }
                let record = ObjectRecord {
                    key: ObjectKey::Handle(obj_handle),
                    handle: obj_handle,
                    type_code,
                    is_entity,
                    common: rec.common,
                    payload,
                    unconsumed_bits,
                };
                db.push_object(ctx, record)?;
            }
            if replaced_records > 0 {
                losses.push(DwgLossCode::TextReplaced.note(format!(
                    "{replaced_records} object record(s) hold UTF-16 text with an unpaired surrogate, stated as U+FFFD"
                )));
            }
            if duplicate_offsets > 0 {
                losses.push(DwgLossCode::ContainerNoncanonical.note(format!(
                    "{duplicate_offsets} duplicate object offset(s) in AcDb:Handles skipped"
                )));
            }
        }
    }

    db.finalize_references(ctx, losses)?;

    Ok(DatabaseRead {
        db,
        objects_loaded,
        handle_crc_mismatches,
    })
}

fn parse_template_measurement(bytes: &[u8], version: DwgVersion) -> Option<i16> {
    let mut v = View::over_retained(bytes);
    let desc_units = usize::from(v.u16_le()?);
    let desc_bytes = if version.is_at_least_r2007() {
        desc_units.checked_mul(2)?
    } else {
        desc_units
    };
    v.skip(desc_bytes)?;
    let raw = v.u16_le()?;
    if raw <= 1 {
        i16::try_from(raw).ok()
    } else {
        None
    }
}

fn parse_classes(
    sec: &[u8],
    version: DwgVersion,
    maint_version: u8,
    codepage: u16,
) -> Result<(Vec<ClassEntry>, bool), BitError> {
    let sent_off = memchr::memmem::find(sec, &CLASS_BEGIN_SENTINEL).ok_or(BitError::Eof)?;
    let after_sent = sent_off.checked_add(16).ok_or(BitError::LengthOverflow)?;
    let start_bit = after_sent.checked_mul(8).ok_or(BitError::LengthOverflow)?;
    let mut r = BitReader::window(
        sec,
        start_bit,
        sec.len().checked_mul(8).ok_or(BitError::LengthOverflow)?,
        version,
        codepage,
    )?;
    let size = index_from_u32(r.read_rl()?);

    if !version.is_at_least_r2004() {
        let end_byte = after_sent
            .checked_add(4)
            .and_then(|v| v.checked_add(size))
            .ok_or(BitError::LengthOverflow)?
            .min(sec.len());
        let mut classes = Vec::new();
        while (r.position() >> 3)
            .checked_add(1)
            .is_some_and(|p| p < end_byte)
        {
            if classes.len() >= MAX_CLASSES {
                return Err(BitError::InvalidLength);
            }
            let number = r.read_bs()?;
            let proxy_flags = r.read_bs()?;
            let app_name = r.read_tv()?;
            let cpp_name = r.read_tv()?;
            let dxf_name = r.read_tv()?;
            let is_zombie = r.read_b()?;
            let item_class_id = r.read_bs()?;
            classes.push(ClassEntry {
                number,
                proxy_flags,
                app_name,
                cpp_name,
                dxf_name,
                is_zombie,
                item_class_id,
                num_instances: 0,
                dwg_version: 0,
                maint_version: 0,
            });
        }
        return Ok((classes, r.replaced_text()));
    }

    let mut header_bits = 160_usize;
    if (version.is_at_least_r2010() && maint_version > 3) || version.is_at_least_r2018() {
        let _hsize = r.read_rl()?;
        header_bits = header_bits
            .checked_add(32)
            .ok_or(BitError::LengthOverflow)?;
    }
    let mut str_reader = if version.is_at_least_r2007() {
        let bitsize = index_from_u32(r.read_rl()?);
        let end_bit = sent_off
            .checked_mul(8)
            .and_then(|v| v.checked_add(header_bits))
            .and_then(|v| v.checked_add(bitsize))
            .ok_or(BitError::LengthOverflow)?;
        let (_, bounds) = open_string_stream(sec, end_bit, version, codepage)?;
        match bounds {
            Some((s, e)) => Some(BitReader::window(sec, s, e, version, codepage)?),
            None => Some(BitReader::window(sec, 0, 0, version, codepage)?),
        }
    } else {
        None
    };

    let max_num = r.read_bs()?;
    let _c1 = r.read_rc()?;
    let _c2 = r.read_rc()?;
    let _b1 = r.read_b()?;
    if max_num < 500 {
        return Ok((Vec::new(), false));
    }
    let count = usize::from(max_num.checked_sub(499).ok_or(BitError::InvalidLength)?);
    if count > MAX_CLASSES {
        return Err(BitError::InvalidLength);
    }

    let mut classes = Vec::new();
    for _ in 0..count {
        let number = r.read_bs()?;
        let proxy_flags = r.read_bs()?;
        let (app_name, cpp_name, dxf_name) = if let Some(ref mut sr) = str_reader {
            (sr.read_tu()?, sr.read_tu()?, sr.read_tu()?)
        } else {
            (r.read_tv()?, r.read_tv()?, r.read_tv()?)
        };
        let is_zombie = r.read_b()?;
        let item_class_id = r.read_bs()?;
        let num_instances = r.read_bl()?;
        let dwg_version = r.read_bl()?;
        let maint_ver = r.read_bl()?;
        let _u1 = r.read_bl()?;
        let _u2 = r.read_bl()?;
        classes.push(ClassEntry {
            number,
            proxy_flags,
            app_name,
            cpp_name,
            dxf_name,
            is_zombie,
            item_class_id,
            num_instances,
            dwg_version,
            maint_version: maint_ver,
        });
    }
    let replaced = str_reader.is_some_and(|reader| reader.replaced_text());
    Ok((classes, replaced))
}

fn parse_header(
    sec: &[u8],
    version: DwgVersion,
    maint_version: u8,
    codepage: u16,
    measurement: Option<i16>,
    losses: &mut Vec<LossNote>,
) -> Result<HeaderVars, BitError> {
    let sent_off = memchr::memmem::find(sec, &VARIABLE_BEGIN_SENTINEL).ok_or(BitError::Eof)?;
    let start_bit = sent_off
        .checked_add(16)
        .and_then(|v| v.checked_mul(8))
        .ok_or(BitError::LengthOverflow)?;
    let total_bits = sec.len().checked_mul(8).ok_or(BitError::LengthOverflow)?;
    let mut r = BitReader::window(sec, start_bit, total_bits, version, codepage)?;
    let size = index_from_u32(r.read_rl()?);
    let extra_4 =
        if (version.is_at_least_r2010() && maint_version > 3) || version.is_at_least_r2018() {
            4_usize
        } else {
            0_usize
        };
    let crc_off = sent_off
        .checked_add(20)
        .and_then(|v| v.checked_add(extra_4))
        .and_then(|v| v.checked_add(size));
    match crc_off.and_then(|off| off.checked_add(18).map(|end| (off, end))) {
        Some((off, end)) if end <= sec.len() => {
            let stored_crc = off
                .checked_add(2)
                .and_then(|crc_end| sec.get(off..crc_end))
                .and_then(|slice| View::over_retained(slice).u16_le())
                .unwrap_or(0);
            if let Some(crc_slice) = sent_off.checked_add(16).and_then(|s| sec.get(s..off)) {
                let calc_crc = crc16_dwg(0xC0C1, crc_slice);
                if stored_crc != calc_crc {
                    losses.push(DwgLossCode::HeaderUnreadable.note(format!(
                        "AcDb:Header CRC-16 mismatch (stored 0x{stored_crc:04x}, computed 0x{calc_crc:04x})"
                    )));
                }
            }
            if off.checked_add(2).and_then(|s| sec.get(s..end))
                != Some(VARIABLE_END_SENTINEL.as_slice())
            {
                losses.push(
                    DwgLossCode::HeaderUnreadable
                        .note("AcDb:Header trailing 16-byte end sentinel mismatch"),
                );
            }
        }
        _ => {
            losses.push(
                DwgLossCode::HeaderUnreadable
                    .note("AcDb:Header declared length extends past section bounds"),
            );
        }
    }

    let (mut hdl_opt, str_opt) = if version.is_at_least_r2007() {
        let mut endbits = sent_off
            .checked_mul(8)
            .and_then(|v| v.checked_add(160))
            .ok_or(BitError::LengthOverflow)?;
        if (version.is_at_least_r2010() && maint_version > 3) || version.is_at_least_r2018() {
            let _bitsize_hi = r.read_rl()?;
            endbits = endbits.checked_add(32).ok_or(BitError::LengthOverflow)?;
        }
        let bitsize = index_from_u32(r.read_rl()?);
        let hdl_start = endbits
            .checked_add(bitsize)
            .ok_or(BitError::LengthOverflow)?;
        if hdl_start > total_bits {
            return Err(BitError::InvalidLength);
        }
        let header_bits =
            if (version.is_at_least_r2010() && maint_version > 3) || version.is_at_least_r2018() {
                192_usize
            } else {
                160_usize
            };
        let str_end = sent_off
            .checked_mul(8)
            .and_then(|v| v.checked_add(header_bits))
            .and_then(|v| v.checked_add(bitsize))
            .ok_or(BitError::LengthOverflow)?;
        if str_end > total_bits {
            return Err(BitError::InvalidLength);
        }
        let hdl = BitReader::window(sec, hdl_start, total_bits, version, codepage)?;
        let (_, str_bounds) = open_string_stream(sec, str_end, version, codepage)?;
        let str_r = str_bounds
            .map(|(s, e)| BitReader::window(sec, s, e, version, codepage))
            .transpose()?;
        (Some(hdl), str_r)
    } else {
        (None, None)
    };

    let read_h =
        |data: &mut BitReader<'_>, hdl: &mut Option<BitReader<'_>>| -> Result<u64, BitError> {
            if let Some(hr) = hdl.as_mut() {
                Ok(hr.read_h()?.value)
            } else {
                Ok(data.read_h()?.value)
            }
        };

    let mut vars = HeaderVars {
        measurement,
        ..HeaderVars::default()
    };

    if version.is_at_least_r2013() {
        vars.required_versions = Some(r.read_bll()?);
    }
    for _ in 0..4 {
        r.read_bd()?;
    }
    if !version.is_at_least_r2007() {
        for _ in 0..4 {
            r.read_tv()?;
        }
    }
    let _unknown_8 = r.read_bl()?;
    let _unknown_9 = r.read_bl()?;
    if !version.is_at_least_r2000() {
        let _unknown_10 = r.read_bs()?;
    }
    if !version.is_at_least_r2004() {
        let _vx_tbl = read_h(&mut r, &mut hdl_opt)?;
    }
    let _dimaso = r.read_b()?;
    let _dimsho = r.read_b()?;
    if !version.is_at_least_r2000() {
        let _dimsav = r.read_b()?;
    }
    for _ in 0..7 {
        r.read_b()?;
    }
    if !version.is_at_least_r2000() {
        let _blipmode = r.read_b()?;
    }
    if version.is_at_least_r2004() {
        let _unknown_11 = r.read_b()?;
    }
    for _ in 0..4 {
        r.read_b()?;
    }
    if !version.is_at_least_r2000() {
        let _attreq = r.read_b()?;
        let _attdia = r.read_b()?;
    }
    let _mirrtext = r.read_b()?;
    let _worldview = r.read_b()?;
    if !version.is_at_least_r2000() {
        let _wireframe = r.read_b()?;
    }
    vars.tilemode = Some(r.read_b()?);
    let _plimcheck = r.read_b()?;
    let _visretain = r.read_b()?;
    if !version.is_at_least_r2000() {
        let _delobj = r.read_b()?;
    }
    let _dispsilh = r.read_b()?;
    let _pellipse = r.read_b()?;
    let _proxygraphics = r.read_bs()?;
    if !version.is_at_least_r2000() {
        let _dragmode = r.read_bs()?;
    }
    let _treedepth = r.read_bs()?;
    vars.lunits = Some(r.read_bs()?);
    vars.luprec = Some(r.read_bs()?);
    vars.aunits = Some(r.read_bs()?);
    vars.auprec = Some(r.read_bs()?);
    if !version.is_at_least_r2000() {
        let _osmode = r.read_bs()?;
    }
    let _attmode = r.read_bs()?;
    if !version.is_at_least_r2000() {
        let _coords = r.read_bs()?;
    }
    vars.pdmode = Some(r.read_bs()?);
    if !version.is_at_least_r2000() {
        let _pickstyle = r.read_bs()?;
    }
    if version.is_at_least_r2004() {
        for _ in 0..3 {
            r.read_bl()?;
        }
    }
    // USERI1..5 (5) + SPLINESEGS..TEXTQLTY (14) = 19 BS
    for _ in 0..19 {
        r.read_bs()?;
    }
    vars.ltscale = Some(r.read_bd()?);
    vars.textsize = Some(r.read_bd()?);
    let _tracewid = r.read_bd()?;
    let _sketchinc = r.read_bd()?;
    let _filletrad = r.read_bd()?;
    let _thickness = r.read_bd()?;
    let _angbase = r.read_bd()?;
    vars.pdsize = Some(r.read_bd()?);
    vars.plinewid = Some(r.read_bd()?);
    // USERR1..5 (5) + CHAMFERA..D (4) + FACETRES + CMLSCALE = 11 BD
    for _ in 0..11 {
        r.read_bd()?;
    }
    vars.celtscale = Some(r.read_bd()?);
    if !version.is_at_least_r2007() {
        vars.menu = Some(r.read_tv()?);
    }
    let _tducreate = r.read_timebll()?;
    let _tduupdate = r.read_timebll()?;
    if version.is_at_least_r2004() {
        for _ in 0..3 {
            r.read_bl()?;
        }
    }
    let _tdindwg = r.read_timebll()?;
    let _tdusrtimer = r.read_timebll()?;
    vars.cecolor = Some(r.read_cmc(None)?);
    vars.handseed = Some(r.read_h()?.value);
    vars.clayer = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.textstyle = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.celtype = Some(read_h(&mut r, &mut hdl_opt)?);
    if version.is_at_least_r2007() {
        vars.cmaterial = Some(read_h(&mut r, &mut hdl_opt)?);
    }
    vars.dimstyle = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.cmlstyle = Some(read_h(&mut r, &mut hdl_opt)?);
    if version.is_at_least_r2000() {
        vars.psvpscale = Some(r.read_bd()?);
    }
    vars.pinsbase = Some(r.read_3bd()?);
    vars.pextmin = Some(r.read_3bd()?);
    vars.pextmax = Some(r.read_3bd()?);
    vars.plimmin = Some(r.read_2rd()?);
    vars.plimmax = Some(r.read_2rd()?);
    vars.pelevation = Some(r.read_bd()?);
    vars.pucsorg = Some(r.read_3bd()?);
    vars.pucsxdir = Some(r.read_3bd()?);
    vars.pucsydir = Some(r.read_3bd()?);
    vars.pucsname = Some(read_h(&mut r, &mut hdl_opt)?);
    if version.is_at_least_r2000() {
        read_h(&mut r, &mut hdl_opt)?;
        r.read_bs()?;
        read_h(&mut r, &mut hdl_opt)?;
        for _ in 0..6 {
            r.read_3bd()?;
        }
    }
    vars.insbase = Some(r.read_3bd()?);
    vars.extmin = Some(r.read_3bd()?);
    vars.extmax = Some(r.read_3bd()?);
    vars.limmin = Some(r.read_2rd()?);
    vars.limmax = Some(r.read_2rd()?);
    vars.elevation = Some(r.read_bd()?);
    vars.ucsorg = Some(r.read_3bd()?);
    vars.ucsxdir = Some(r.read_3bd()?);
    vars.ucsydir = Some(r.read_3bd()?);
    vars.ucsname = Some(read_h(&mut r, &mut hdl_opt)?);
    if version.is_at_least_r2000() {
        read_h(&mut r, &mut hdl_opt)?;
        r.read_bs()?;
        read_h(&mut r, &mut hdl_opt)?;
        for _ in 0..6 {
            r.read_3bd()?;
        }
        if !version.is_at_least_r2007() {
            let _dimpost = r.read_tv()?;
            let _dimapost = r.read_tv()?;
        }
    }
    if !version.is_at_least_r2000() {
        for _ in 0..11 {
            r.read_b()?;
        }
        r.read_rc()?;
        r.read_rc()?;
        r.read_b()?;
        r.read_b()?;
        r.read_rc()?;
        r.read_rc()?;
        r.read_rc()?;
        r.read_b()?;
        for _ in 0..4 {
            r.read_rc()?;
        }
        for _ in 0..6 {
            r.read_bs()?;
        }
        read_h(&mut r, &mut hdl_opt)?;
    }
    vars.dimscale = Some(r.read_bd()?);
    vars.dimasz = Some(r.read_bd()?);
    // DIMEXO..DIMTM = 7 BD
    for _ in 0..7 {
        r.read_bd()?;
    }
    if version.is_at_least_r2007() {
        r.read_bd()?;
        r.read_bd()?;
        r.read_bs()?;
        r.read_cmc(None)?;
    }
    if version.is_at_least_r2000() {
        for _ in 0..6 {
            r.read_b()?;
        }
        for _ in 0..3 {
            r.read_bs()?;
        }
    }
    if version.is_at_least_r2007() {
        r.read_bs()?;
    }
    vars.dimtxt = Some(r.read_bd()?);
    for _ in 0..7 {
        r.read_bd()?;
    }
    if !version.is_at_least_r2000() {
        for _ in 0..5 {
            r.read_tv()?;
        }
    }
    if version.is_at_least_r2000() {
        r.read_bd()?;
        r.read_b()?;
        r.read_bs()?;
        for _ in 0..4 {
            r.read_b()?;
        }
    }
    for _ in 0..3 {
        r.read_cmc(None)?;
    }
    if version.is_at_least_r2000() {
        for _ in 0..11 {
            r.read_bs()?;
        }
        r.read_b()?;
        r.read_b()?;
        for _ in 0..4 {
            r.read_bs()?;
        }
        r.read_b()?;
        r.read_bs()?;
    }
    if version.is_at_least_r2007() {
        r.read_b()?;
    }
    if version.is_at_least_r2010() {
        r.read_b()?;
        r.read_bd()?;
        r.read_bd()?;
    }
    if version.is_at_least_r2000() {
        for _ in 0..5 {
            read_h(&mut r, &mut hdl_opt)?;
        }
    }
    if version.is_at_least_r2007() {
        for _ in 0..3 {
            read_h(&mut r, &mut hdl_opt)?;
        }
    }
    if version.is_at_least_r2000() {
        r.read_bs()?;
        r.read_bs()?;
    }

    vars.block_control = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.layer_control = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.style_control = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.ltype_control = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.view_control = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.ucs_control = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.vport_control = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.appid_control = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.dimstyle_control = Some(read_h(&mut r, &mut hdl_opt)?);
    if !version.is_at_least_r2004() {
        vars.vx_control = Some(read_h(&mut r, &mut hdl_opt)?);
    }
    vars.dict_acad_group = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.dict_acad_mlinestyle = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.dict_named_object = Some(read_h(&mut r, &mut hdl_opt)?);

    if version.is_at_least_r2000() {
        let _tstackalign = r.read_bs()?;
        let _tstacksize = r.read_bs()?;
        if !version.is_at_least_r2007() {
            vars.hyperlink_base = Some(r.read_tv()?);
            vars.stylesheet = Some(r.read_tv()?);
        }
        vars.dict_layout = Some(read_h(&mut r, &mut hdl_opt)?);
        vars.dict_plotsettings = Some(read_h(&mut r, &mut hdl_opt)?);
        vars.dict_plotstylename = Some(read_h(&mut r, &mut hdl_opt)?);
    }
    if version.is_at_least_r2004() {
        vars.dict_material = Some(read_h(&mut r, &mut hdl_opt)?);
        vars.dict_color = Some(read_h(&mut r, &mut hdl_opt)?);
    }
    if version.is_at_least_r2007() {
        vars.dict_visualstyle = Some(read_h(&mut r, &mut hdl_opt)?);
    }
    if version.is_at_least_r2013() {
        read_h(&mut r, &mut hdl_opt)?;
    }
    if version.is_at_least_r2000() {
        let flags = r.read_bl()?;
        vars.lwdisplay = Some((flags & 0x200) == 0);
        vars.insunits = Some(r.read_bs()?);
        let cepsntype = r.read_bs()?;
        if cepsntype == 3 {
            read_h(&mut r, &mut hdl_opt)?;
        }
        if !version.is_at_least_r2007() {
            vars.fingerprint_guid = Some(r.read_tv()?);
            vars.version_guid = Some(r.read_tv()?);
        }
    }
    if version.is_at_least_r2004() {
        for _ in 0..6 {
            r.read_rc()?;
        }
        r.read_bs()?;
        r.read_bs()?;
        r.read_rc()?;
        r.read_rc()?;
        if !version.is_at_least_r2007() {
            vars.project_name = Some(r.read_tv()?);
        }
    }
    vars.block_record_pspace = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.block_record_mspace = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.ltype_bylayer = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.ltype_byblock = Some(read_h(&mut r, &mut hdl_opt)?);
    vars.ltype_continuous = Some(read_h(&mut r, &mut hdl_opt)?);

    if let Some(mut sr) = str_opt {
        if let Err(err) = read_header_strings(&mut sr, version, &mut vars) {
            losses.push(
                DwgLossCode::HeaderUnreadable
                    .note(format!("AcDb:Header string stream truncated: {err}")),
            );
        }
        if sr.replaced_text() {
            losses.push(DwgLossCode::TextReplaced.note(
                "AcDb:Header holds UTF-16 text with an unpaired surrogate, stated as U+FFFD",
            ));
        }
    }

    vars.parsed = true;
    Ok(vars)
}

fn read_header_strings(
    sr: &mut BitReader<'_>,
    version: DwgVersion,
    vars: &mut HeaderVars,
) -> Result<(), BitError> {
    for _ in 0..4 {
        sr.read_tu()?;
    }
    vars.menu = Some(sr.read_tu()?);
    let _dimpost = sr.read_tu()?;
    let _dimapost = sr.read_tu()?;
    if version.is_at_least_r2010() {
        let _dimaltmzs = sr.read_tu()?;
        let _dimmzs = sr.read_tu()?;
    }
    vars.hyperlink_base = Some(sr.read_tu()?);
    vars.stylesheet = Some(sr.read_tu()?);
    vars.fingerprint_guid = Some(sr.read_tu()?);
    vars.version_guid = Some(sr.read_tu()?);
    vars.project_name = Some(sr.read_tu()?);
    Ok(())
}

type HandleMapEntries = Vec<(u64, i64)>;

fn parse_handle_map(
    ctx: &DecodeContext<'_>,
    sec: &[u8],
    version: DwgVersion,
    codepage: u16,
    work: &WorkBudget,
) -> Result<(HandleMapEntries, usize), &'static str> {
    let mut entries: HandleMapEntries = Vec::new();
    let mut mismatches = 0_usize;
    let mut pos = 0_usize;
    let total = sec.len();

    while pos.checked_add(2).is_some_and(|p| p <= total) {
        if !work.charge() {
            return Err("work bound exceeded");
        }
        let sec_start = pos;
        let len_bytes = cadmpeg_core::bytes::take_at_checked(sec, &mut pos, 2).map_err(
            |error| match error {
                cadmpeg_core::bytes::RangeError::Truncated => "truncated handle page size",
                cadmpeg_core::bytes::RangeError::Overflow
                | cadmpeg_core::bytes::RangeError::AddressSpace => "handle page offset overflow",
            },
        )?;
        let page_size = usize::from(
            View::over_retained(len_bytes)
                .u16_be()
                .ok_or("truncated handle page size")?,
        );
        if page_size <= 2 {
            break;
        }
        if page_size > MAX_HANDLE_PAGE_BYTES {
            return Err("handle page size exceeds 2050 bytes");
        }
        let page_end = sec_start
            .checked_add(page_size)
            .ok_or("handle page offset overflow")?;
        if page_end > total {
            return Err("handle page extends past section end");
        }
        let start_bit = pos.checked_mul(8).ok_or("handle bit overflow")?;
        let end_bit = page_end.checked_mul(8).ok_or("handle bit overflow")?;
        let mut r = BitReader::window(sec, start_bit, end_bit, version, codepage)
            .map_err(|_| "invalid handle page bit range")?;

        let mut last_handle = 0_u64;
        let mut last_offset = 0_i64;
        while (r.position() >> 3) < page_end {
            if !work.charge() {
                return Err("work bound exceeded");
            }
            let prev_pos = r.position();
            let h_delta = r.read_umc().map_err(|_| "invalid handle delta")?;
            let o_delta = r.read_mc().map_err(|_| "invalid offset delta")?;
            if r.position() == prev_pos {
                break;
            }
            // wrapping-exception: DWG handle map deltas wrap modulo 2^64
            last_handle = last_handle.wrapping_add(h_delta);
            last_offset = last_offset
                .checked_add(i64::from(o_delta))
                .ok_or("handle map offset overflow")?;
            if entries.len() >= MAX_HANDLE_MAP_ENTRIES {
                return Err("handle map entry count exceeds cap");
            }
            if entries.len() == entries.capacity() {
                let grow = entries.capacity().max(64);
                let byte_cost = cadmpeg_core::decode::u64_from_index(grow)
                    .checked_mul(16)
                    .ok_or("handle map retained byte overflow")?;
                ctx.retain_bytes(byte_cost, "dwg handle map")
                    .map_err(|_| "handle map exceeded retained byte budget")?;
                entries
                    .try_reserve(grow)
                    .map_err(|_| "handle map allocation failed")?;
            }
            entries.push((last_handle, last_offset));
        }

        pos = page_end;
        if let Some(crc_pair) = pos.checked_add(2).and_then(|end| sec.get(pos..end)) {
            let stored = View::over_retained(crc_pair)
                .u16_be()
                .ok_or("truncated handle page CRC")?;
            if let Some(page_slice) = sec.get(sec_start..pos) {
                let calc = crc16_dwg(0xC0C1, page_slice);
                if stored != calc {
                    mismatches = mismatches
                        .checked_add(1)
                        .ok_or("CRC mismatch count overflow")?;
                }
            }
            pos = pos.checked_add(2).ok_or("handle page offset overflow")?;
        }
    }
    Ok((entries, mismatches))
}

fn locate_second_header_handles(
    root: View<'_>,
    version: DwgVersion,
    codepage: u16,
) -> Option<View<'_>> {
    let bytes = root.window();
    let idx = memchr::memmem::find(bytes, &SECOND_HEADER_BEGIN_SENTINEL)?;
    let start = idx.checked_add(16)?;
    let mut r = BitReader::window(
        bytes,
        start.checked_mul(8)?,
        bytes.len().checked_mul(8)?,
        version,
        codepage,
    )
    .ok()?;
    let _size = r.read_rl().ok()?;
    let _addr = r.read_bl().ok()?;
    r.skip_bits(88).ok()?; // version string
    let _maint = r.read_rc().ok()?;
    let _flag = r.read_rc().ok()?;
    let _dwg_vers = r.read_bs().ok()?;
    let _cp = r.read_rs().ok()?;
    let num_sections = usize::from(r.read_bs().ok()?).min(6);
    for _ in 0..num_sections {
        let nr = r.read_rc().ok()?;
        let addr = index_from_u32(r.read_bl().ok()?);
        let size = index_from_u32(r.read_bl().ok()?);
        if nr == 2 && size > 0 {
            let abs_start = root.start().checked_add(addr)?;
            let abs_end = abs_start.checked_add(size)?;
            return root.child(abs_start, abs_end);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bits::BitWriter;

    #[test]
    fn parse_header_reports_bad_crc_and_sentinel_without_refusing() {
        let mut w = BitWriter::new(DwgVersion::Ac1015);
        for _ in 0..4 {
            w.write_bd(0.0);
        }
        for _ in 0..4 {
            w.write_tv("");
        }
        let body = w.finish();
        let mut sec = Vec::new();
        sec.extend_from_slice(&VARIABLE_BEGIN_SENTINEL);
        sec.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
        sec.extend_from_slice(&body);
        let crc_off = sec.len();
        let crc = crc16_dwg(0xC0C1, &sec[16..crc_off]) ^ 0xFFFF; // corrupt CRC
        sec.extend_from_slice(&crc.to_le_bytes());
        sec.extend_from_slice(&[0xAA; 16]); // corrupt end sentinel

        let mut losses = Vec::new();
        // parse_header returns Err on truncated body, while recording CRC and end-sentinel losses.
        assert!(parse_header(&sec, DwgVersion::Ac1015, 0, 30, Some(1), &mut losses).is_err());
        assert!(
            losses
                .iter()
                .filter(|n| DwgLossCode::HeaderUnreadable.matches(n))
                .count()
                >= 2,
            "expected CRC and end-sentinel losses, got: {losses:?}"
        );

        let mut short = Vec::new();
        short.extend_from_slice(&VARIABLE_BEGIN_SENTINEL);
        short.extend_from_slice(&1024_u32.to_le_bytes());
        let mut losses2 = Vec::new();
        assert!(parse_header(&short, DwgVersion::Ac1015, 0, 30, Some(1), &mut losses2).is_err());
        assert!(losses2
            .iter()
            .any(|n| DwgLossCode::HeaderUnreadable.matches(n)));
    }
}
