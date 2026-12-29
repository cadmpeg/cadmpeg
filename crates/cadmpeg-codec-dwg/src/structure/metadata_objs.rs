// SPDX-License-Identifier: Apache-2.0
//! Dictionaries, extension dictionaries, `XRECORD` payloads, `DICTIONARYVAR`,
//! `APPID`, extended entity data (`EED`), reactors, header variables, and
//! document/custom properties.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::{NativeField, NativeRecord, NativeToken};
use cadmpeg_ir::report::loss::LossNote;

use crate::bits::{decode_codepage_bytes, BitError};
use crate::dialect::DwgVersion;
use crate::ids::ObjectKey;
use crate::model::{AppIdEntry, DwgDatabase, ObjectPayload, XRecordData};
use crate::record::RecordStreams;

use super::blocks::push_attr;
use super::{
    charge_native_records, read_common_table_flags, DocumentProperties, HandleTargets,
    MAX_NATIVE_STRUCTURE_RECORDS, MAX_RESBUF_BYTES,
};

/// Decoded resbuf entry extracted from `XRECORD` or `EED` byte streams.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ResbufValue {
    Text(String),
    Int16(i16),
    Int32(i32),
    Float(f64),
    Point3([f64; 3]),
    HandleHex(String),
    BinaryHex(String),
}

/// Parses an `APPID` table record (`0x43`) with the verified
/// `COMMON_TABLE_FLAGS` field order and version split.
pub(crate) fn parse_appid(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let common = read_common_table_flags(rec)?;
    let _unknown = rec.data.read_rc()?;
    Ok(ObjectPayload::AppId(Box::new(AppIdEntry {
        key: Some(ObjectKey::Handle(rec.common.handle())),
        name: common.name,
    })))
}

/// Parses an `XRECORD` object (`0x4F`), preserving raw resbuf bytes and all
/// trailing object-ID handles (stopping when fewer than 8 padding bits remain).
pub(crate) fn parse_xrecord(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let data_bytes = usize::try_from(rec.data.read_bl()?).map_err(|_| BitError::InvalidLength)?;
    if data_bytes > MAX_RESBUF_BYTES || data_bytes > rec.raw_bytes.len() {
        return Err(BitError::InvalidLength);
    }
    let raw_bytes = rec.data.read_bytes(data_bytes)?;
    let cloning = if rec.version.is_at_least_r2000() {
        Some(rec.data.read_bs()?)
    } else {
        None
    };
    let mut objid_handles = Vec::new();
    while rec.handles.remaining() >= 8 {
        objid_handles.push(rec.read_handle()?);
    }
    Ok(ObjectPayload::XRecord(Box::new(XRecordData {
        raw_bytes,
        cloning,
        objid_handles,
    })))
}

/// Decodes a compact `EED` (extended entity data) byte payload into typed
/// values where unambiguous. Returns `None` if malformed or truncated.
pub(crate) fn decode_eed_bytes(bytes: &[u8], version: DwgVersion) -> Option<Vec<ResbufValue>> {
    let mut pos = 0_usize;
    let mut out = Vec::new();
    while pos < bytes.len() {
        let code = bytes[pos];
        pos = pos.checked_add(1)?;
        match code {
            // String: R2007+ stores u16 LE char count + UTF-16LE units; R13..R2004
            // stores u8 byte len + u16 BE codepage + bytes.
            0 => {
                if version.is_at_least_r2007() {
                    if pos.checked_add(2)? > bytes.len() {
                        return None;
                    }
                    // endian-exception: reconstructed-scalar
                    let char_len = usize::from(u16::from_le_bytes([bytes[pos], bytes[pos + 1]]));
                    pos = pos.checked_add(2)?;
                    let byte_len = char_len.checked_mul(2)?;
                    let end = pos.checked_add(byte_len)?;
                    if end > bytes.len() {
                        return None;
                    }
                    let mut units = Vec::with_capacity(char_len.min(256));
                    for pair in bytes[pos..end].chunks_exact(2) {
                        // endian-exception: reconstructed-scalar
                        units.push(u16::from_le_bytes([pair[0], pair[1]]));
                    }
                    out.push(ResbufValue::Text(String::from_utf16_lossy(&units)));
                    pos = end;
                } else {
                    if pos.checked_add(3)? > bytes.len() {
                        return None;
                    }
                    let len = usize::from(bytes[pos]);
                    // endian-exception: reconstructed-scalar
                    let cp = u16::from_be_bytes([bytes[pos + 1], bytes[pos + 2]]);
                    pos = pos.checked_add(3)?;
                    let end = pos.checked_add(len)?;
                    if end > bytes.len() {
                        return None;
                    }
                    let text = decode_codepage_bytes(&bytes[pos..end], cp);
                    out.push(ResbufValue::Text(text));
                    pos = end;
                }
            }
            // Control string `{` / `}`
            2 => {
                if pos >= bytes.len() {
                    return None;
                }
                let ch = if bytes[pos] == 0 { "{" } else { "}" };
                out.push(ResbufValue::Text(ch.to_owned()));
                pos = pos.checked_add(1)?;
            }
            // Layer name or database handle (8 bytes big-endian)
            3 | 5 => {
                let end = pos.checked_add(8)?;
                if end > bytes.len() {
                    return None;
                }
                let mut hex = String::with_capacity(16);
                for b in &bytes[pos..end] {
                    if std::fmt::write(&mut hex, format_args!("{b:02x}")).is_err() {}
                }
                out.push(ResbufValue::HandleHex(hex));
                pos = end;
            }
            // Binary chunk: 1-byte length + bytes
            4 => {
                if pos >= bytes.len() {
                    return None;
                }
                let len = usize::from(bytes[pos]);
                pos = pos.checked_add(1)?;
                let end = pos.checked_add(len)?;
                if end > bytes.len() {
                    return None;
                }
                out.push(ResbufValue::BinaryHex(lower_hex_bytes(&bytes[pos..end])));
                pos = end;
            }
            // 3D point / vector / world direction (3 * f64 LE)
            10..=13 => {
                let end = pos.checked_add(24)?;
                if end > bytes.len() {
                    return None;
                }
                let x = read_f64_le(&bytes[pos..pos + 8])?;
                let y = read_f64_le(&bytes[pos + 8..pos + 16])?;
                let z = read_f64_le(&bytes[pos + 16..pos + 24])?;
                out.push(ResbufValue::Point3([x, y, z]));
                pos = end;
            }
            // Real / distance / scale factor (f64 LE)
            40..=42 => {
                let end = pos.checked_add(8)?;
                if end > bytes.len() {
                    return None;
                }
                out.push(ResbufValue::Float(read_f64_le(&bytes[pos..end])?));
                pos = end;
            }
            // 16-bit integer (i16 LE)
            70 => {
                let end = pos.checked_add(2)?;
                if end > bytes.len() {
                    return None;
                }
                // endian-exception: reconstructed-scalar
                out.push(ResbufValue::Int16(i16::from_le_bytes([
                    bytes[pos],
                    bytes[pos + 1],
                ])));
                pos = end;
            }
            // 32-bit integer (i32 LE)
            71 => {
                let end = pos.checked_add(4)?;
                if end > bytes.len() {
                    return None;
                }
                // endian-exception: reconstructed-scalar
                out.push(ResbufValue::Int32(i32::from_le_bytes([
                    bytes[pos],
                    bytes[pos + 1],
                    bytes[pos + 2],
                    bytes[pos + 3],
                ])));
                pos = end;
            }
            _ => return None,
        }
    }
    Some(out)
}

fn read_f64_le(slice: &[u8]) -> Option<f64> {
    let arr: [u8; 8] = slice.try_into().ok()?;
    // endian-exception: reconstructed-scalar
    Some(f64::from_le_bytes(arr))
}

fn lower_hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        if std::fmt::write(&mut out, format_args!("{b:02x}")).is_err() {}
    }
    out
}

fn resolve_attr_target(handle: u64, targets: &HandleTargets) -> Option<AttributeTarget> {
    if let Some(def) = targets.definitions.get(&handle) {
        return Some(AttributeTarget::ProductDefinition(def.clone()));
    }
    if let Some(occs) = targets.occurrences.get(&handle) {
        if let Some(first) = occs.first() {
            return Some(AttributeTarget::Occurrence(first.clone()));
        }
    }
    if let Some(bodies) = targets.bodies.get(&handle) {
        if let Some(first) = bodies.first() {
            return Some(AttributeTarget::Body(first.clone()));
        }
    }
    if let Some(d) = targets.drawings.get(&handle) {
        return Some(AttributeTarget::Drawing(d.clone()));
    }
    if let Some(p) = targets.pmi.get(&handle) {
        return Some(AttributeTarget::Pmi(p.clone()));
    }
    if let Some(t) = targets.tessellations.get(&handle) {
        return Some(AttributeTarget::Tessellation(t.clone()));
    }
    if let Some(l) = targets.layers.get(&handle) {
        let arena = cadmpeg_core::text::NonBlankString::new("presentation_layers")?;
        return Some(AttributeTarget::Record {
            arena,
            id: Identity::from(l.clone()),
        });
    }
    None
}

/// Maps header variables, document/custom properties, dictionaries, extension
/// dictionaries, `XRECORD`s, `DICTIONARYVAR`s, `EED`, and reactors into `ir`.
pub(crate) fn map_header_dicts_and_extras(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    db: &DwgDatabase,
    doc_props: &DocumentProperties,
    targets: &HandleTargets,
    ir: &mut CadIr,
    _losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut attrs_out: Vec<SourceAttribute> = Vec::new();
    let doc_key = ObjectKey::Handle(0);

    // Header variables relevant to consumers of the model.
    let h = &db.header;
    let (units, _, _, _) = db.resolved_units();
    push_attr(
        ctx,
        &mut attrs_out,
        doc_key,
        AttributeTarget::Document,
        "dwg.header.units",
        vec![
            Some(AttributeValue::String(units.label().to_owned())),
            h.insunits.map(|v| AttributeValue::Integer(i64::from(v))),
            h.measurement.map(|v| AttributeValue::Integer(i64::from(v))),
        ],
    )?;
    if let (Some(lu), Some(lp)) = (h.lunits, h.luprec) {
        push_attr(
            ctx,
            &mut attrs_out,
            doc_key,
            AttributeTarget::Document,
            "dwg.header.linear_format",
            vec![
                Some(AttributeValue::Integer(i64::from(lu))),
                Some(AttributeValue::Integer(i64::from(lp))),
            ],
        )?;
    }
    if let (Some(au), Some(ap)) = (h.aunits, h.auprec) {
        push_attr(
            ctx,
            &mut attrs_out,
            doc_key,
            AttributeTarget::Document,
            "dwg.header.angular_format",
            vec![
                Some(AttributeValue::Integer(i64::from(au))),
                Some(AttributeValue::Integer(i64::from(ap))),
            ],
        )?;
    }
    if let (Some(lo), Some(hi)) = (h.extmin, h.extmax) {
        push_attr(
            ctx,
            &mut attrs_out,
            doc_key,
            AttributeTarget::Document,
            "dwg.header.extents",
            vec![AttributeValue::vector(lo), AttributeValue::vector(hi)],
        )?;
    }
    if let (Some(lo), Some(hi)) = (h.limmin, h.limmax) {
        push_attr(
            ctx,
            &mut attrs_out,
            doc_key,
            AttributeTarget::Document,
            "dwg.header.limits",
            vec![AttributeValue::vector(lo), AttributeValue::vector(hi)],
        )?;
    }
    if let (Some(lo), Some(hi)) = (h.pextmin, h.pextmax) {
        push_attr(
            ctx,
            &mut attrs_out,
            doc_key,
            AttributeTarget::Document,
            "dwg.header.paper_extents",
            vec![AttributeValue::vector(lo), AttributeValue::vector(hi)],
        )?;
    }
    if let (Some(lo), Some(hi)) = (h.plimmin, h.plimmax) {
        push_attr(
            ctx,
            &mut attrs_out,
            doc_key,
            AttributeTarget::Document,
            "dwg.header.paper_limits",
            vec![AttributeValue::vector(lo), AttributeValue::vector(hi)],
        )?;
    }
    if let (Some(org), Some(xdir), Some(ydir)) = (h.ucsorg, h.ucsxdir, h.ucsydir) {
        push_attr(
            ctx,
            &mut attrs_out,
            doc_key,
            AttributeTarget::Document,
            "dwg.header.ucs",
            vec![
                AttributeValue::vector(org),
                AttributeValue::vector(xdir),
                AttributeValue::vector(ydir),
            ],
        )?;
    }
    for (name, val) in [
        (
            "dwg.header.ltscale",
            h.ltscale.and_then(AttributeValue::float),
        ),
        (
            "dwg.header.celtscale",
            h.celtscale.and_then(AttributeValue::float),
        ),
        (
            "dwg.header.tilemode",
            h.tilemode.map(AttributeValue::Boolean),
        ),
        (
            "dwg.header.lwdisplay",
            h.lwdisplay.map(AttributeValue::Boolean),
        ),
        (
            "dwg.header.elevation",
            h.elevation.and_then(AttributeValue::float),
        ),
        (
            "dwg.header.pelevation",
            h.pelevation.and_then(AttributeValue::float),
        ),
        (
            "dwg.header.psvpscale",
            h.psvpscale.and_then(AttributeValue::float),
        ),
        (
            "dwg.header.clayer",
            h.clayer
                .and_then(|lh| db.resolve_handle(lh))
                .and_then(|rec| match &rec.payload {
                    ObjectPayload::Layer(layer) => Some(AttributeValue::String(layer.name.clone())),
                    _ => None,
                }),
        ),
        (
            "dwg.header.pdmode",
            h.pdmode.map(|v| AttributeValue::Integer(i64::from(v))),
        ),
        (
            "dwg.header.pdsize",
            h.pdsize.and_then(AttributeValue::float),
        ),
        (
            "dwg.header.insbase",
            h.insbase.and_then(AttributeValue::vector),
        ),
        (
            "dwg.header.pinsbase",
            h.pinsbase.and_then(AttributeValue::vector),
        ),
        (
            "dwg.header.hyperlink_base",
            h.hyperlink_base.clone().map(AttributeValue::String),
        ),
        (
            "dwg.header.fingerprint_guid",
            h.fingerprint_guid.clone().map(AttributeValue::String),
        ),
        (
            "dwg.header.version_guid",
            h.version_guid.clone().map(AttributeValue::String),
        ),
        (
            "dwg.header.project_name",
            h.project_name.clone().map(AttributeValue::String),
        ),
    ] {
        if let Some(v) = val {
            push_attr(
                ctx,
                &mut attrs_out,
                doc_key,
                AttributeTarget::Document,
                name,
                vec![Some(v)],
            )?;
        }
    }

    // Document SummaryInfo and custom properties.
    for (name, val) in [
        ("dwg.summary.title", &doc_props.title),
        ("dwg.summary.subject", &doc_props.subject),
        ("dwg.summary.author", &doc_props.author),
        ("dwg.summary.keywords", &doc_props.keywords),
        ("dwg.summary.comments", &doc_props.comments),
        ("dwg.summary.last_saved_by", &doc_props.last_saved_by),
        ("dwg.summary.revision_number", &doc_props.revision_number),
        ("dwg.summary.hyperlink_base", &doc_props.hyperlink_base),
    ] {
        if let Some(s) = val {
            push_attr(
                ctx,
                &mut attrs_out,
                doc_key,
                AttributeTarget::Document,
                name,
                vec![Some(AttributeValue::String(s.clone()))],
            )?;
        }
    }
    for (k, v) in &doc_props.custom_properties {
        let name = format!("dwg.custom.{k}");
        push_attr(
            ctx,
            &mut attrs_out,
            doc_key,
            AttributeTarget::Document,
            &name,
            vec![Some(AttributeValue::String(v.clone()))],
        )?;
    }

    // Build APPID lookup for EED attribution.
    let mut appid_names: BTreeMap<u64, &str> = BTreeMap::new();
    for &idx in &db.appids {
        let rec = &db.objects[idx.index()];
        if let ObjectPayload::AppId(a) = &rec.payload {
            appid_names.insert(rec.handle, a.name.as_str());
        }
    }

    // Dictionaries, extension dictionaries, DICTIONARYVAR, XRECORD, EED, reactors.
    let mut dict_records: Vec<NativeRecord> = Vec::new();
    let mut xrec_records: Vec<NativeRecord> = Vec::new();
    let mut eed_records: Vec<NativeRecord> = Vec::new();
    let mut reactor_records: Vec<NativeRecord> = Vec::new();

    for rec in &db.objects {
        match &rec.payload {
            ObjectPayload::Dictionary(dict) => {
                if dict_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                    if let Some(nid) = super::native_identity("dict", rec.key) {
                        let pairs = dict
                            .entries
                            .iter()
                            .map(|(k, h)| format!("{k}=0x{h:x}"))
                            .collect::<Vec<_>>();
                        let mut fields = vec![
                            (
                                "owner_handle".to_owned(),
                                NativeField::Text(format!(
                                    "0x{:x}",
                                    rec.common.owner().unwrap_or(0)
                                )),
                            ),
                            (
                                "hard_owner".to_owned(),
                                NativeField::Text(dict.is_hard_owner.to_string()),
                            ),
                            (
                                "cloning".to_owned(),
                                NativeField::Text(dict.cloning.to_string()),
                            ),
                            ("entries".to_owned(), NativeField::TextList(pairs)),
                        ];
                        if let Some(def) = dict.default_handle {
                            fields.push((
                                "default_handle".to_owned(),
                                NativeField::Text(format!("0x{def:x}")),
                            ));
                        }
                        dict_records.push(NativeRecord::from_identity(nid, fields));
                    }
                }
            }
            ObjectPayload::DictionaryVar { schema, value } => {
                let owner_h = rec.common.owner().unwrap_or(0);
                if dict_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                    if let Some(nid) = super::native_identity("dictvar", rec.key) {
                        dict_records.push(NativeRecord::from_identity(
                            nid,
                            [
                                (
                                    "kind".to_owned(),
                                    NativeField::Text("dictionary_var".to_owned()),
                                ),
                                ("schema".to_owned(), NativeField::Text(schema.to_string())),
                                ("value".to_owned(), NativeField::Text(value.clone())),
                            ],
                        ));
                    }
                }
                if !value.is_empty() {
                    if let Some(target) = resolve_attr_target(owner_h, targets) {
                        let key_name = format!("dwg.dictvar.h{:x}", rec.handle);
                        push_attr(
                            ctx,
                            &mut attrs_out,
                            rec.key,
                            target,
                            &key_name,
                            vec![
                                Some(AttributeValue::Integer(i64::from(*schema))),
                                Some(AttributeValue::String(value.clone())),
                            ],
                        )?;
                    }
                }
            }
            _ => {}
        }

        if let ObjectPayload::XRecord(xr) = &rec.payload {
            if xrec_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                if let Some(nid) = super::native_identity("xrecord", rec.key) {
                    let hex_payload = NativeBytes::from(xr.raw_bytes.clone()).to_string();
                    let handles = xr
                        .objid_handles
                        .iter()
                        .map(|h| format!("0x{h:x}"))
                        .collect::<Vec<_>>();
                    xrec_records.push(NativeRecord::from_identity(
                        nid,
                        [
                            (
                                "owner_handle".to_owned(),
                                NativeField::Text(format!(
                                    "0x{:x}",
                                    rec.common.owner().unwrap_or(0)
                                )),
                            ),
                            ("data_hex".to_owned(), NativeField::Text(hex_payload)),
                            ("object_ids".to_owned(), NativeField::TextList(handles)),
                        ],
                    ));
                }
            }
        }

        // Preserve EED by application.
        let eed = match &rec.common {
            crate::record::CommonData::Entity(e) => &e.eed,
            crate::record::CommonData::Object(o) => &o.eed,
        };
        if !eed.is_empty() {
            let target = resolve_attr_target(rec.handle, targets);
            for (ei, chunk) in eed.iter().enumerate() {
                let app_h = chunk.app_handle.resolve(rec.handle);
                let app_name = appid_names.get(&app_h).copied().unwrap_or("UNKNOWN_APP");
                if let (Some(tgt), Some(ver)) = (target.clone(), db.version) {
                    if let Some(decoded) = decode_eed_bytes(&chunk.bytes, ver) {
                        if decoded.len() == 1 {
                            let attr_val = match &decoded[0] {
                                ResbufValue::Text(s) => Some(AttributeValue::String(s.clone())),
                                ResbufValue::Int16(v) => {
                                    Some(AttributeValue::Integer(i64::from(*v)))
                                }
                                ResbufValue::Int32(v) => {
                                    Some(AttributeValue::Integer(i64::from(*v)))
                                }
                                ResbufValue::Float(v) => AttributeValue::float(*v),
                                ResbufValue::Point3(p) => AttributeValue::vector(*p),
                                ResbufValue::HandleHex(h) => {
                                    Some(AttributeValue::Reference(format!("0x{h}")))
                                }
                                ResbufValue::BinaryHex(_) => None,
                            };
                            if let Some(av) = attr_val {
                                let name = format!("dwg.eed.{app_name}");
                                push_attr(
                                    ctx,
                                    &mut attrs_out,
                                    rec.key,
                                    tgt,
                                    &name,
                                    vec![Some(av)],
                                )?;
                                continue;
                            }
                        }
                    }
                }
                if eed_records.len() < MAX_NATIVE_STRUCTURE_RECORDS {
                    let kind = format!("eed-{ei}");
                    if let Some(nid) = super::native_identity(&kind, rec.key) {
                        eed_records.push(NativeRecord::from_identity(
                            nid,
                            [
                                (
                                    "object_handle".to_owned(),
                                    NativeField::Text(format!("0x{:x}", rec.handle)),
                                ),
                                ("app".to_owned(), NativeField::Text(app_name.to_owned())),
                                (
                                    "data_hex".to_owned(),
                                    NativeField::Text(
                                        NativeBytes::new(chunk.bytes.as_slice()).to_string(),
                                    ),
                                ),
                            ],
                        ));
                    }
                }
            }
        }

        // Preserve reactors and extension dictionary links.
        let reactors = rec.common.reactors();
        let xdic = rec.common.xdic();
        if (!reactors.is_empty() || xdic.is_some())
            && reactor_records.len() < MAX_NATIVE_STRUCTURE_RECORDS
        {
            if let Some(nid) = super::native_identity("links", rec.key) {
                let rlist = reactors
                    .iter()
                    .map(|h| format!("0x{h:x}"))
                    .collect::<Vec<_>>();
                let mut fields = vec![(
                    "object_handle".to_owned(),
                    NativeField::Text(format!("0x{:x}", rec.handle)),
                )];
                if let Some(xd) = xdic {
                    fields.push((
                        "xdic_handle".to_owned(),
                        NativeField::Text(format!("0x{xd:x}")),
                    ));
                }
                if !rlist.is_empty() {
                    fields.push(("reactors".to_owned(), NativeField::TextList(rlist)));
                }
                reactor_records.push(NativeRecord::from_identity(nid, fields));
            }
        }
    }

    ir.model.attributes.extend(attrs_out);
    if !dict_records.is_empty() {
        charge_native_records(ctx, &dict_records, "dwg dictionary records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("dictionaries", dict_records)
            .map_err(|e| {
                CodecError::Malformed(format!("failed to store dictionary records: {e}"))
            })?;
    }
    if !xrec_records.is_empty() {
        charge_native_records(ctx, &xrec_records, "dwg XRECORD records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("xrecords", xrec_records)
            .map_err(|e| CodecError::Malformed(format!("failed to store XRECORD records: {e}")))?;
    }
    if !eed_records.is_empty() {
        charge_native_records(ctx, &eed_records, "dwg EED records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("eed", eed_records)
            .map_err(|e| CodecError::Malformed(format!("failed to store EED records: {e}")))?;
    }
    if !reactor_records.is_empty() {
        charge_native_records(ctx, &reactor_records, "dwg object link records")?;
        ir.native
            .own_mut(token)
            .set_arena_records("object_links", reactor_records)
            .map_err(|e| {
                CodecError::Malformed(format!("failed to store object link records: {e}"))
            })?;
    }
    Ok(())
}
