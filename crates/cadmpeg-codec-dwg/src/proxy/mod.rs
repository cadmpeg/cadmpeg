// SPDX-License-Identifier: Apache-2.0
//! `PROXY_ENTITY` (`0x1F2`), `PROXY_OBJECT` (`0x1F3`), `from_dxf == 1` typed
//! DXF group decoding, named `dwg:proxies` native records (including unparsed
//! custom classes `>= 500`), and proxy-graphics extraction.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod graphics;

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::{push_json_str, NativeRecord, NativeToken};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::bits::{BitError, BitReader};
use crate::dialect::DwgVersion;
use crate::ids;
use crate::loss::DwgLossCode;
use crate::model::{DwgDatabase, ObjectPayload};
use crate::record::{CommonData, RecordStreams};

/// Maximum DXF groups decoded out of a `from_dxf == 1` proxy payload.
// resource-cap: MAX_PROXY_DXF_GROUPS = 1
const MAX_PROXY_DXF_GROUPS: usize = 8192;

/// Maximum raw proxy bytes retained in a native record summary.
// resource-cap: MAX_PROXY_PREVIEW_BYTES = 2
const MAX_PROXY_PREVIEW_BYTES: usize = 16 * 1024 * 1024;

/// Maximum work units granted to decode one entity's proxy-graphics stream.
// resource-cap: MAX_PG_WORK = 1
const MAX_PG_WORK: usize = 2 * 1024 * 1024;

/// Decoded value of one DXF group inside a `from_dxf == 1` proxy payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ProxyDxfValue {
    String(String),
    Point([f64; 3]),
    Real(f64),
    Int16(i16),
    Int8(i8),
    Bool(bool),
    Int32(i32),
    Int64(u64),
    BinaryLen(usize),
    Handle(u64),
}

/// Parsed `PROXY_ENTITY` or `PROXY_OBJECT` record payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ProxyRecord {
    pub(crate) is_entity: bool,
    pub(crate) proxy_id: u16,
    pub(crate) class_id: Option<u32>,
    pub(crate) class_name: Option<String>,
    pub(crate) version: u32,
    pub(crate) from_dxf: bool,
    pub(crate) data_numbits: usize,
    pub(crate) dxf_groups: Vec<(i16, ProxyDxfValue)>,
    pub(crate) objids: Vec<u64>,
}

/// Parses a `PROXY_ENTITY` (`0x1F2`) record.
pub(crate) fn parse_proxy_entity(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_proxy_inner(rec, true)
}

/// Parses a `PROXY_OBJECT` (`0x1F3`) record.
pub(crate) fn parse_proxy_object(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_proxy_inner(rec, false)
}

fn parse_proxy_inner(
    rec: &mut RecordStreams<'_>,
    is_entity: bool,
) -> Result<ObjectPayload, BitError> {
    let class_id = if rec.version.is_at_least_r2000() {
        Some(rec.data.read_bl()?)
    } else {
        None
    };
    let class_name = if rec.version.is_at_least_r2004() {
        Some(rec.read_string()?)
    } else {
        None
    };
    let version = if rec.version.is_at_least_r2018() {
        let dwg_v = rec.data.read_bl()?;
        let maint_v = rec.data.read_bl()?;
        (maint_v << 16) | (dwg_v & 0xFFFF)
    } else {
        rec.data.read_bl()?
    };
    let from_dxf = if rec.version.is_at_least_r2000() {
        rec.data.read_b()?
    } else {
        false
    };

    let data_numbits = rec.data.remaining();
    let payload_end = rec.data.end();

    let mut objids = Vec::new();
    while rec.handles.remaining() >= 8 {
        objids.push(rec.read_handle()?);
    }

    let dxf_groups = if from_dxf && data_numbits >= 4 {
        let groups = decode_proxy_dxf_groups(
            &mut rec.data,
            rec.strings.as_mut(),
            rec.version.is_at_least_r2007(),
            &objids,
        );
        // Consume any trailing padding/unparsed tail in the proxy payload so
        // callers report the proxy cleanly as framed rather than unconsumed.
        rec.data.seek(payload_end)?;
        if let Some(sr) = rec.strings.as_mut() {
            let s_end = sr.end();
            sr.seek(s_end)?;
        }
        groups
    } else {
        rec.data.seek(payload_end)?;
        if let Some(sr) = rec.strings.as_mut() {
            let s_end = sr.end();
            sr.seek(s_end)?;
        }
        Vec::new()
    };

    Ok(ObjectPayload::Slice(Box::new(ProxyRecord {
        is_entity,
        proxy_id: rec.type_code,
        class_id,
        class_name,
        version,
        from_dxf,
        data_numbits,
        dxf_groups,
        objids,
    })))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DxfValType {
    String,
    Point3d,
    Real,
    Int16,
    Int8,
    Bool,
    Int32,
    Int64,
    Binary,
    Handle,
    Invalid,
}

const fn dxf_value_type(gc: i16) -> DxfValType {
    match gc {
        0..=9
        | 100..=109
        | 300..=309
        | 410..=419
        | 430..=439
        | 470..=479
        | 999..=1003
        | 1005..=1009 => DxfValType::String,
        10..=19 | 110..=119 | 210..=219 | 1010..=1013 => DxfValType::Point3d,
        20..=59 | 120..=149 | 220..=239 | 460..=469 | 1014..=1059 => DxfValType::Real,
        60..=79 | 170..=179 | 270..=279 | 370..=389 | 400..=409 | 1060..=1070 => DxfValType::Int16,
        90..=99 | 420..=429 | 440..=459 | 1071 => DxfValType::Int32,
        160..=169 => DxfValType::Int64,
        280..=289 => DxfValType::Int8,
        290..=299 => DxfValType::Bool,
        310..=319 | 1004 => DxfValType::Binary,
        320..=369 | 390..=399 | 480..=481 => DxfValType::Handle,
        _ => DxfValType::Invalid,
    }
}

/// Decodes typed DXF groups from a `from_dxf == 1` proxy record whose
/// data and R2007+ trailing string sub-streams have already been split.
///
/// On R2007+ (`has_str_stream == true`), callers must have already consumed the
/// leading `"cn:<cppname>"` string from `str_reader`.
fn decode_proxy_dxf_groups(
    dat: &mut BitReader<'_>,
    mut str_reader: Option<&mut BitReader<'_>>,
    has_str_stream: bool,
    objids: &[u64],
) -> Vec<(i16, ProxyDxfValue)> {
    let Ok(proxy_id) = dat.read_bl() else {
        return Vec::new();
    };
    let Ok(_class_id) = dat.read_bl() else {
        return Vec::new();
    };
    if proxy_id != 0x1F2 && proxy_id != 0x1F3 {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut objid_cursor = 0_usize;
    while dat.remaining() >= 2 && out.len() < MAX_PROXY_DXF_GROUPS {
        let Ok(code_u16) = dat.read_bs() else {
            break;
        };
        if code_u16 == 0 {
            break;
        }
        // endian-exception: reconstructed-scalar
        let code = i16::from_le_bytes(code_u16.to_le_bytes());
        let val = match dxf_value_type(code) {
            DxfValType::String => {
                let s = if let Some(sr) = str_reader.as_mut() {
                    if sr.remaining() > 0 {
                        match sr.read_tu() {
                            Ok(s) => s,
                            Err(_) => break,
                        }
                    } else {
                        String::new()
                    }
                } else if has_str_stream {
                    String::new()
                } else {
                    match dat.read_tv() {
                        Ok(s) => s,
                        Err(_) => break,
                    }
                };
                ProxyDxfValue::String(s)
            }
            DxfValType::Point3d => match dat.read_3bd() {
                Ok(p) => ProxyDxfValue::Point(p),
                Err(_) => break,
            },
            DxfValType::Real => match dat.read_bd() {
                Ok(v) => {
                    let converted = if (50..=59).contains(&code) {
                        v.to_degrees()
                    } else {
                        v
                    };
                    ProxyDxfValue::Real(converted)
                }
                Err(_) => break,
            },
            DxfValType::Int16 => match dat.read_bs_signed() {
                Ok(v) => ProxyDxfValue::Int16(v),
                Err(_) => break,
            },
            DxfValType::Int8 => match dat.read_bs_signed() {
                Ok(v) => ProxyDxfValue::Int8(i8::try_from(v).unwrap_or(0)),
                Err(_) => break,
            },
            DxfValType::Bool => match dat.read_bs() {
                Ok(v) => ProxyDxfValue::Bool(v != 0),
                Err(_) => break,
            },
            DxfValType::Int32 => match dat.read_bl_signed() {
                Ok(v) => ProxyDxfValue::Int32(v),
                Err(_) => break,
            },
            DxfValType::Int64 => match dat.read_bll() {
                Ok(v) => ProxyDxfValue::Int64(v),
                Err(_) => break,
            },
            DxfValType::Binary => match dat.read_bs() {
                Ok(len_u16) => {
                    let len = usize::from(len_u16);
                    let Some(skip_len) = len.checked_mul(8) else {
                        break;
                    };
                    if dat.skip_bits(skip_len).is_err() {
                        break;
                    }
                    ProxyDxfValue::BinaryLen(len)
                }
                Err(_) => break,
            },
            DxfValType::Handle => {
                let h = objids.get(objid_cursor).copied().unwrap_or(0);
                let Some(next_cursor) = objid_cursor.checked_add(1) else {
                    break;
                };
                objid_cursor = next_cursor;
                ProxyDxfValue::Handle(h)
            }
            DxfValType::Invalid => break,
        };
        out.push((code, val));
    }
    out
}

/// Maximum decoded DXF groups serialized into one `dwg:proxies` native record.
// resource-cap: MAX_SERIALIZED_DXF_GROUPS = 1
const MAX_SERIALIZED_DXF_GROUPS: usize = 256;

/// Emits `dwg:proxies` native records for `PROXY_ENTITY`, `PROXY_OBJECT`, and
/// unparsed custom class records (`type_code >= 500`), and decodes proxy
/// graphics stored on those entities into CADIR geometry/tessellations/text.
pub(crate) fn apply_proxies(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    db: &DwgDatabase,
    unit_scale: f64,
    display_only: &std::collections::BTreeSet<u64>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let version = db.version.unwrap_or(DwgVersion::Ac1018);
    let def_index = crate::owners::DefinitionIndex::build(db, display_only);
    let layers = crate::looks::palette::layer_lookup(db);
    let dbcolors: std::collections::HashMap<u64, crate::bits::DwgColor> =
        crate::looks::parse::collect_dbcolors(&db.objects)
            .into_iter()
            .collect();
    let mut records = Vec::new();
    let mut unsupported_totals: BTreeMap<u32, usize> = BTreeMap::new();
    let mut unresolved_color_books = 0_usize;
    let mut malformed_graphics = 0_usize;
    let mut replaced_graphics = 0_usize;
    let mut off_outline = 0_usize;

    for rec in &db.objects {
        if let Some(owner) = rec.common.owner() {
            if display_only.contains(&owner) {
                continue;
            }
        }
        let proxy_ref = match &rec.payload {
            ObjectPayload::Slice(payload) => payload.downcast_ref::<ProxyRecord>(),
            _ => None,
        };
        let is_unparsed_custom =
            rec.type_code >= 500 && matches!(rec.payload, ObjectPayload::Unparsed);
        if proxy_ref.is_none() && !is_unparsed_custom {
            continue;
        }

        let class_num = proxy_ref
            .and_then(|p| p.class_id)
            .and_then(|c| u16::try_from(c).ok())
            .unwrap_or(rec.type_code);
        let cls = db.class_by_number(class_num);
        let class_name = cls
            .map(|c| {
                if c.cpp_name.is_empty() {
                    c.dxf_name.as_str()
                } else {
                    c.cpp_name.as_str()
                }
            })
            .or_else(|| proxy_ref.and_then(|p| p.class_name.as_deref()))
            .unwrap_or("");
        let app_name = cls.map_or("", |c| c.app_name.as_str());
        let dxf_name = cls.map_or("", |c| c.dxf_name.as_str());
        let label = if !dxf_name.is_empty() {
            Some(dxf_name)
        } else if !class_name.is_empty() {
            Some(class_name)
        } else {
            None
        };

        let pg_summary = if let CommonData::Entity(ent) = &rec.common {
            if !ent.preview.is_empty() && ent.preview.len() <= MAX_PROXY_PREVIEW_BYTES {
                let layer = ent.layer.and_then(|h| layers.get(&h).copied());
                let resolved = crate::looks::palette::resolve_entity_look(
                    db,
                    &crate::looks::palette::EntityLookInput {
                        color: &ent.color,
                        color_book_handle: ent.color_book_handle,
                        ltype_flags: ent.ltype_flags,
                        ltype_handle: ent.ltype,
                        linewt_code: ent.linewt,
                        plotstyle_flags: ent.plotstyle_flags,
                        plotstyle_handle: ent.plotstyle,
                        material_flags: ent.material_flags,
                        material_handle: ent.material,
                        invisible: ent.invisible,
                        layer,
                    },
                    None,
                    &dbcolors,
                );
                if resolved.color_book_unresolved {
                    if let Some(next) = unresolved_color_books.checked_add(1) {
                        unresolved_color_books = next;
                    }
                }
                let owner_def = def_index.owner_def_for_record(rec);
                let pg_budget = ent
                    .preview
                    .len()
                    .checked_mul(64)
                    .map_or(MAX_PG_WORK, |work| work.clamp(65_536, MAX_PG_WORK));
                let pg_work = WorkBudget::new(pg_budget);
                let sum = graphics::decode_proxy_graphics(
                    graphics::ProxyGraphicsInput {
                        entity_key: rec.key,
                        preview: &ent.preview,
                        version,
                        codepage: db.codepage,
                        unit_scale,
                        owner_def,
                        label,
                        default_color: Some(resolved.color),
                        work: &pg_work,
                    },
                    ir,
                );
                if sum.replaced_text {
                    replaced_graphics = replaced_graphics.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("replaced proxy text count overflow".to_owned())
                    })?;
                }
                if sum.malformed {
                    malformed_graphics = malformed_graphics.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("malformed proxy count overflow".to_owned())
                    })?;
                }
                off_outline = off_outline
                    .checked_add(sum.off_outline)
                    .ok_or_else(|| CodecError::Malformed("proxy face count overflow".to_owned()))?;
                for (op, cnt) in &sum.unsupported_opcodes {
                    let entry = unsupported_totals.entry(*op).or_insert(0);
                    *entry = entry.checked_add(*cnt).ok_or_else(|| {
                        CodecError::Malformed("unsupported proxy opcode count overflow".to_owned())
                    })?;
                }
                Some(sum)
            } else {
                None
            }
        } else {
            None
        };

        let kind = if let Some(p) = proxy_ref {
            if p.is_entity {
                "proxy_entity"
            } else {
                "proxy_object"
            }
        } else if rec.is_entity {
            "custom_entity"
        } else {
            "custom_object"
        };

        let mut depth = 1_usize;
        let mut json = String::with_capacity(256);
        json.push_str("{\"kind\":");
        push_json_str(&mut json, kind);
        json.push_str(",\"handle\":\"");
        push_fmt(&mut json, format_args!("{:x}", rec.handle));
        json.push_str("\",\"type_code\":");
        json.push_str(&class_num.to_string());
        if !class_name.is_empty() {
            json.push_str(",\"class_name\":");
            push_json_str(&mut json, class_name);
        }
        if !dxf_name.is_empty() {
            json.push_str(",\"dxf_name\":");
            push_json_str(&mut json, dxf_name);
        }
        if !app_name.is_empty() {
            json.push_str(",\"app_name\":");
            push_json_str(&mut json, app_name);
        }
        if let Some(p) = proxy_ref {
            json.push_str(",\"version\":");
            json.push_str(&p.version.to_string());
            json.push_str(",\"from_dxf\":");
            json.push_str(if p.from_dxf { "true" } else { "false" });
            json.push_str(",\"data_numbits\":");
            json.push_str(&p.data_numbits.to_string());
            if !p.objids.is_empty() {
                json.push_str(",\"objid_count\":");
                json.push_str(&p.objids.len().to_string());
            }
            if !p.dxf_groups.is_empty() {
                let has_point = p
                    .dxf_groups
                    .iter()
                    .take(MAX_SERIALIZED_DXF_GROUPS)
                    .any(|(_, val)| matches!(val, ProxyDxfValue::Point(_)));
                depth = if has_point { 4 } else { 3 };
                json.push_str(",\"dxf_group_count\":");
                json.push_str(&p.dxf_groups.len().to_string());
                json.push_str(",\"dxf_groups\":[");
                for (i, (code, val)) in p
                    .dxf_groups
                    .iter()
                    .take(MAX_SERIALIZED_DXF_GROUPS)
                    .enumerate()
                {
                    if i > 0 {
                        json.push(',');
                    }
                    json.push_str("{\"code\":");
                    json.push_str(&code.to_string());
                    json.push_str(",\"val\":");
                    push_dxf_value_json(&mut json, val);
                    json.push('}');
                }
                json.push(']');
            }
        }
        if let Some(sum) = pg_summary {
            json.push_str(",\"pg_chunks\":");
            json.push_str(&sum.chunk_count.to_string());
            json.push_str(",\"pg_wires\":");
            json.push_str(&sum.wires_emitted.to_string());
            json.push_str(",\"pg_meshes\":");
            json.push_str(&sum.meshes_emitted.to_string());
            json.push_str(",\"pg_texts\":");
            json.push_str(&sum.texts_emitted.to_string());
            if sum.rays_seen > 0 {
                json.push_str(",\"pg_rays\":");
                json.push_str(&sum.rays_seen.to_string());
            }
            if !sum.unsupported_opcodes.is_empty() {
                depth = depth.max(2);
                json.push_str(",\"pg_unsupported\":{");
                for (i, (op, cnt)) in sum.unsupported_opcodes.iter().enumerate() {
                    if i > 0 {
                        json.push(',');
                    }
                    push_json_str(&mut json, &op.to_string());
                    json.push(':');
                    json.push_str(&cnt.to_string());
                }
                json.push('}');
            }
        }
        json.push('}');

        let id = ids::native_id(kind, rec.key)
            .map_err(|err| CodecError::Malformed(format!("invalid proxy native id: {err}")))?;
        let identity = cadmpeg_ir::ids::Identity::try_from_str(id.as_str())
            .map_err(|err| CodecError::Malformed(format!("invalid proxy identity: {err}")))?;
        let nr = NativeRecord::from_canonical_identity(ctx, identity, json, depth)
            .map_err(|err| CodecError::Malformed(format!("proxy native record: {err}")))?;
        records.push(nr);
    }

    if !records.is_empty() {
        crate::looks::push_native_arena(token, ir, "proxies", records)?;
    }
    if replaced_graphics > 0 {
        losses.push(DwgLossCode::TextReplaced.note(format!(
            "{replaced_graphics} proxy graphics stream(s) hold UTF-16 text with an unpaired surrogate, stated as U+FFFD"
        )));
    }
    if malformed_graphics > 0 {
        losses.push(DwgLossCode::ProxyGraphicsMalformed.note(format!(
            "{malformed_graphics} proxy graphics stream(s) were malformed or truncated"
        )));
    }
    if let Some(message) = cadmpeg_tessellate::outside_outline(off_outline) {
        losses.push(DwgLossCode::MeshFaceCutApproximated.note(message));
    }
    if !unsupported_totals.is_empty() {
        let summary = unsupported_totals
            .iter()
            .map(|(op, cnt)| format!("{op}:{cnt}"))
            .collect::<Vec<_>>()
            .join(",");
        losses.push(DwgLossCode::ProxyGraphicsUnsupported.note(format!(
            "unsupported proxy graphics chunk opcode(s) skipped ({summary})"
        )));
    }
    if unresolved_color_books > 0 {
        losses.push(DwgLossCode::ColorBookUnresolved.note(format!(
            "{unresolved_color_books} proxy entity color-book handle lookup(s) matched no DBCOLOR object"
        )));
    }
    Ok(())
}

fn push_fmt(out: &mut String, args: std::fmt::Arguments<'_>) {
    if std::fmt::write(out, args).is_err() {}
}

fn push_dxf_value_json(out: &mut String, val: &ProxyDxfValue) {
    match val {
        ProxyDxfValue::String(s) => push_json_str(out, s),
        ProxyDxfValue::Point(p) => {
            if p.iter().all(|c| c.is_finite()) {
                push_fmt(out, format_args!("[{:.6},{:.6},{:.6}]", p[0], p[1], p[2]));
            } else {
                out.push_str("null");
            }
        }
        ProxyDxfValue::Real(v) => {
            if v.is_finite() {
                push_fmt(out, format_args!("{v:.6}"));
            } else {
                out.push_str("null");
            }
        }
        ProxyDxfValue::Int16(v) => out.push_str(&v.to_string()),
        ProxyDxfValue::Int8(v) => out.push_str(&v.to_string()),
        ProxyDxfValue::Bool(v) => out.push_str(if *v { "true" } else { "false" }),
        ProxyDxfValue::Int32(v) => out.push_str(&v.to_string()),
        ProxyDxfValue::Int64(v) => out.push_str(&v.to_string()),
        ProxyDxfValue::BinaryLen(n) => push_fmt(out, format_args!("\"bin:{n}\"")),
        ProxyDxfValue::Handle(h) => push_fmt(out, format_args!("\"h:{h:x}\"")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dxf_group_code_classification_covers_ranges() {
        assert_eq!(dxf_value_type(1), DxfValType::String);
        assert_eq!(dxf_value_type(10), DxfValType::Point3d);
        assert_eq!(dxf_value_type(40), DxfValType::Real);
        assert_eq!(dxf_value_type(50), DxfValType::Real);
        assert_eq!(dxf_value_type(70), DxfValType::Int16);
        assert_eq!(dxf_value_type(90), DxfValType::Int32);
        assert_eq!(dxf_value_type(160), DxfValType::Int64);
        assert_eq!(dxf_value_type(280), DxfValType::Int8);
        assert_eq!(dxf_value_type(290), DxfValType::Bool);
        assert_eq!(dxf_value_type(310), DxfValType::Binary);
        assert_eq!(dxf_value_type(330), DxfValType::Handle);
        assert_eq!(dxf_value_type(1071), DxfValType::Int32);
    }

    #[test]
    fn decodes_r2007_from_dxf_proxy_groups() {
        use crate::bits::BitWriter;
        let mut dw = BitWriter::new(DwgVersion::Ac1027);
        dw.write_bl(515); // outer class_id
        dw.write_bl(25); // version
        dw.write_b(true); // from_dxf
        dw.write_bl(0x1F3); // inner proxy_id
        dw.write_bl(515); // inner class_id
        dw.write_bs(1); // string
        dw.write_bs(10); // point3d
        dw.write_bd(1.0);
        dw.write_bd(2.0);
        dw.write_bd(3.0);
        dw.write_bs(50); // angle in radians -> degrees
        dw.write_bd(core::f64::consts::FRAC_PI_2);
        dw.write_bs(70);
        dw.write_bs(42);
        dw.write_bs(330);
        dw.write_bs(0); // terminator
        let data_bits = dw.bit_len();
        let data_bytes = dw.finish();

        let mut sw = BitWriter::new(DwgVersion::Ac1027);
        sw.write_tu("cn:AcDbCustom");
        sw.write_tu("label");
        let str_bits = sw.bit_len();
        let str_bytes = sw.finish();

        let mut hw = BitWriter::new(DwgVersion::Ac1027);
        hw.write_h(2, 0x99);
        let hdl_bits = hw.bit_len();
        let hdl_bytes = hw.finish();

        let mut rec = RecordStreams {
            data: BitReader::window(&data_bytes, 0, data_bits, DwgVersion::Ac1027, 30)
                .expect("data reader"),
            strings: Some(
                BitReader::window(&str_bytes, 0, str_bits, DwgVersion::Ac1027, 30)
                    .expect("str reader"),
            ),
            handles: BitReader::window(&hdl_bytes, 0, hdl_bits, DwgVersion::Ac1027, 30)
                .expect("hdl reader"),
            raw_bytes: &data_bytes,
            version: DwgVersion::Ac1027,
            codepage: 30,
            type_code: 0x1F3,
            type_name: "PROXY_OBJECT".to_owned(),
            is_entity: false,
            common: CommonData::Object(Box::default()),
        };

        let ObjectPayload::Slice(box_any) = parse_proxy_object(&mut rec).expect("parse proxy")
        else {
            panic!("expected slice payload");
        };
        let parsed = box_any
            .downcast_ref::<ProxyRecord>()
            .expect("ProxyRecord payload");
        assert_eq!(parsed.class_name.as_deref(), Some("cn:AcDbCustom"));
        assert!(parsed.from_dxf);
        let groups = &parsed.dxf_groups;
        assert_eq!(groups.len(), 5);
        assert_eq!(groups[0], (1, ProxyDxfValue::String("label".to_owned())));
        assert_eq!(groups[1], (10, ProxyDxfValue::Point([1.0, 2.0, 3.0])));
        if let (50, ProxyDxfValue::Real(deg)) = groups[2] {
            assert!((deg - 90.0).abs() < 1e-9);
        } else {
            panic!("expected angle real");
        }
        assert_eq!(groups[3], (70, ProxyDxfValue::Int16(42)));
        assert_eq!(groups[4], (330, ProxyDxfValue::Handle(0x99)));
    }

    #[test]
    fn from_dxf_false_proxy_consumes_trailing_string_stream() {
        use crate::bits::BitWriter;
        let mut dw = BitWriter::new(DwgVersion::Ac1032);
        dw.write_bl(552);
        dw.write_bl(31);
        dw.write_bl(125);
        dw.write_b(false); // from_dxf = false
        let data_bits = dw.bit_len();
        let data_bytes = dw.finish();

        let mut sw = BitWriter::new(DwgVersion::Ac1032);
        sw.write_tu("cn:AcDbOpaque");
        sw.write_tu("{\"opaque\":true}");
        let str_bits = sw.bit_len();
        let str_bytes = sw.finish();

        let mut rec = RecordStreams {
            data: BitReader::window(&data_bytes, 0, data_bits, DwgVersion::Ac1032, 30)
                .expect("data reader"),
            strings: Some(
                BitReader::window(&str_bytes, 0, str_bits, DwgVersion::Ac1032, 30)
                    .expect("str reader"),
            ),
            handles: BitReader::window(&[], 0, 0, DwgVersion::Ac1032, 30).expect("hdl reader"),
            raw_bytes: &data_bytes,
            version: DwgVersion::Ac1032,
            codepage: 30,
            type_code: 0x1F3,
            type_name: "PROXY_OBJECT".to_owned(),
            is_entity: false,
            common: CommonData::Object(Box::default()),
        };

        let ObjectPayload::Slice(box_any) = parse_proxy_object(&mut rec).expect("parse proxy")
        else {
            panic!("expected slice payload");
        };
        let parsed = box_any
            .downcast_ref::<ProxyRecord>()
            .expect("ProxyRecord payload");
        assert_eq!(parsed.class_name.as_deref(), Some("cn:AcDbOpaque"));
        assert!(!parsed.from_dxf);
        assert!(rec.finish().is_clean());
    }
}
