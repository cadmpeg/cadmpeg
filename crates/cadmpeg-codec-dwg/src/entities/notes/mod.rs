// SPDX-License-Identifier: Apache-2.0
//! Drawing annotations slice (`TEXT`, `MTEXT`, `RTEXT`, `ARCALIGNEDTEXT`,
//! `STYLE`, `FIELD`, `FIELDLIST`, all nine dimension types, `DIMSTYLE`,
//! `DIMASSOC`, `LEADER`, `MULTILEADER`, `MLEADERSTYLE`, `TOLERANCE`,
//! `ACAD_TABLE`, `TABLECONTENT`, `TABLEGEOMETRY`, `TABLESTYLE`,
//! `CELLSTYLEMAP`, center mark/line actions, and revision cloud XDATA).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod dimensions;
pub(crate) mod leaders;
pub(crate) mod tables;
pub(crate) mod text;

#[cfg(test)]
mod tests;

use crate::loss::DwgLossCode;
use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::ids::{BodyId, LayerId, PmiId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::bits::{decode_codepage_bytes, BitReader};
use crate::dialect::DwgVersion;
use crate::ids;
use crate::model::{DimStyleEntry, DwgDatabase, ObjectPayload, ObjectRecord, StyleEntry};
use crate::record::CommonData;
use crate::space::{arbitrary_axis_frame, ocs_to_wcs_mm};

use self::dimensions::{DimAssocData, DimensionData};
use self::leaders::{LeaderData, MleaderStyleData, MultileaderData, ToleranceData};
use self::tables::{TableData, TableStyleData};
use self::text::{ArcAlignedTextData, FieldData, MtextData, RtextData, StyleTtfInfo, TextData};

/// Shared read-only lookup tables assembled before emitting notes into CADIR.
pub(crate) struct NotesContext<'a> {
    pub(crate) db: &'a DwgDatabase,
    pub(crate) scale: f64,
    pub(crate) app_names: HashMap<u64, String>,
    pub(crate) styles: HashMap<u64, &'a StyleEntry>,
    pub(crate) style_ttf: HashMap<u64, StyleTtfInfo>,
    pub(crate) dimstyles: HashMap<u64, &'a DimStyleEntry>,
    pub(crate) fields: HashMap<u64, &'a FieldData>,
    pub(crate) mleaderstyles: HashMap<u64, &'a MleaderStyleData>,
    pub(crate) tablestyles: HashMap<u64, &'a TableStyleData>,
    pub(crate) dimassocs: HashMap<u64, Vec<&'a DimAssocData>>,
    pub(crate) existing_bodies: HashSet<BodyId>,
    pub(crate) layer_index: HashMap<LayerId, usize>,
    pub(crate) def_index: crate::owners::DefinitionIndex,
}

/// Decoded Extended Entity Data (`EED`) item.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum EedItem {
    String(String),
    Control(u8),
    Handle(u64),
    Real(f64),
    Point([f64; 3]),
    Int16(i16),
    Int32(i32),
    Binary(Vec<u8>),
}

/// Parses raw DWG `EED` payload bytes into typed items.
pub(crate) fn eed_items(bytes: &[u8], version: DwgVersion, codepage: u16) -> Vec<EedItem> {
    let mut out = Vec::new();
    let Ok(mut r) = BitReader::new(bytes, version, codepage) else {
        return out;
    };
    while r.remaining() >= 8 {
        let Ok(code) = r.read_rc() else { break };
        match code {
            0x00 | 0x03 => {
                if version.is_at_least_r2007() {
                    let Ok(units_u16) = r.read_rs() else { break };
                    let units = usize::from(units_u16);
                    let Some(byte_len) = units.checked_mul(2) else {
                        break;
                    };
                    let Ok(slice) = r.read_bytes(byte_len) else {
                        break;
                    };
                    if let Ok(s) = cadmpeg_core::decode::utf16le_lossy_text(&slice, units, true) {
                        out.push(EedItem::String(s));
                    }
                } else {
                    let Ok(len_u8) = r.read_rc() else { break };
                    let Ok(cp_hi) = r.read_rc() else { break };
                    let Ok(cp_lo) = r.read_rc() else { break };
                    // endian-exception: reconstructed-scalar
                    let cp = u16::from_be_bytes([cp_hi, cp_lo]);
                    let Ok(slice) = r.read_bytes(usize::from(len_u8)) else {
                        break;
                    };
                    let eff_cp = if cp == 0 { codepage } else { cp };
                    out.push(EedItem::String(decode_codepage_bytes(&slice, eff_cp)));
                }
            }
            0x02 => {
                let Ok(v) = r.read_rc() else { break };
                out.push(EedItem::Control(v));
            }
            0x04 => {
                let Ok(len_u8) = r.read_rc() else { break };
                let Ok(slice) = r.read_bytes(usize::from(len_u8)) else {
                    break;
                };
                out.push(EedItem::Binary(slice));
            }
            0x05 => {
                let mut val = 0_u64;
                let mut ok = true;
                for _ in 0..8 {
                    match r.read_rc() {
                        Ok(b) => val = (val << 8) | u64::from(b),
                        Err(_) => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    break;
                }
                out.push(EedItem::Handle(val));
            }
            0x0A..=0x0D => {
                let Ok(xyz) = r.read_3rd() else { break };
                out.push(EedItem::Point(xyz));
            }
            0x28..=0x2A => {
                let Ok(v) = r.read_rd() else { break };
                out.push(EedItem::Real(v));
            }
            0x46 => {
                let Ok(raw) = r.read_rs() else { break };
                let wide: i32 = i32::from(raw);
                let signed = if wide >= 0x8000_i32 {
                    wide.checked_sub(0x1_0000_i32)
                } else {
                    Some(wide)
                };
                if let Some(v) = signed.and_then(|s| i16::try_from(s).ok()) {
                    out.push(EedItem::Int16(v));
                }
            }
            0x47 => {
                let Ok(raw) = r.read_rl() else { break };
                let wide: i64 = i64::from(raw);
                let signed = if wide >= 0x8000_0000_i64 {
                    wide.checked_sub(0x1_0000_0000_i64)
                } else {
                    Some(wide)
                };
                if let Some(v) = signed.and_then(|s| i32::try_from(s).ok()) {
                    out.push(EedItem::Int32(v));
                }
            }
            _ => break,
        }
    }
    out
}

/// Builds a proper rigid CADIR [`Transform`] from a WCS origin (mm) and an
/// extrusion direction using the `AutoCAD` arbitrary-axis rule.
pub(crate) fn plane_transform_from_wcs(
    origin_mm: Point3,
    extrusion: [f64; 3],
) -> Option<Transform> {
    let (ax, ay, az) = arbitrary_axis_frame(extrusion);
    Transform::affine([
        [ax[0], ay[0], az[0], origin_mm.x],
        [ax[1], ay[1], az[1], origin_mm.y],
        [ax[2], ay[2], az[2], origin_mm.z],
    ])
}

/// Builds a proper rigid CADIR [`Transform`] from an OCS origin (drawing units)
/// and an extrusion direction, scaling the origin to millimetres.
pub(crate) fn plane_transform_from_ocs(
    origin_ocs: [f64; 3],
    extrusion: [f64; 3],
    scale: f64,
) -> Option<Transform> {
    let wcs = ocs_to_wcs_mm(origin_ocs, extrusion, scale);
    plane_transform_from_wcs(Point3::new(wcs[0], wcs[1], wcs[2]), extrusion)
}

pub(crate) fn codec_name(key: &str) -> Option<CodecName> {
    CodecName::try_from(key.to_owned()).ok()
}

pub(crate) fn insert_opt(
    map: &mut cadmpeg_ir::design::options::NativeOptions,
    key: &str,
    value: NativeOption,
) {
    if let Some(name) = codec_name(key) {
        map.insert(name, value);
    }
}

/// Builds the owning `ProductDefinition` target for an annotation record.
pub(crate) fn owner_targets(
    rec: &ObjectRecord,
    nctx: &NotesContext<'_>,
) -> Vec<InstanceTarget<cadmpeg_ir::pmi::PmiTarget>> {
    let product = nctx.def_index.owner_def_for_record(rec);
    vec![InstanceTarget::new(cadmpeg_ir::pmi::PmiTarget::Product {
        product,
    })]
}

/// Attaches a PMI annotation to the entity's existing presentation layer, if any.
pub(crate) fn attach_to_layer(
    rec: &ObjectRecord,
    pmi_id: &PmiId,
    nctx: &NotesContext<'_>,
    ir: &mut CadIr,
) {
    let Some(layer_h) = rec.common.layer() else {
        return;
    };
    let lid = ids::layer_id(nctx.db.object_key(layer_h));
    if let Some(&idx) = nctx.layer_index.get(&lid) {
        if let Some(layer) = ir.model.presentation_layers.get_mut(idx) {
            layer
                .items
                .insert(InstanceTarget::new(PresentationItem::Pmi {
                    annotation: pmi_id.clone(),
                }));
        }
    }
}

/// Emits all notes, dimensions, leaders, tolerances, tables, and revision
/// cloud indicators stored in `db` into `ir`.
pub(crate) fn emit_notes(
    db: &DwgDatabase,
    display_only: &BTreeSet<u64>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let (_, _, scale, _) = db.resolved_units();
    let mut app_names = HashMap::new();
    let mut styles = HashMap::new();
    let mut dimstyles = HashMap::new();
    let mut fields = HashMap::new();
    let mut mleaderstyles = HashMap::new();
    let mut tablestyles = HashMap::new();
    let mut dimassocs: HashMap<u64, Vec<&DimAssocData>> = HashMap::new();

    for rec in &db.objects {
        match &rec.payload {
            ObjectPayload::AppId(a) => {
                app_names.insert(rec.handle, a.name.clone());
            }
            ObjectPayload::Style(s) => {
                styles.insert(rec.handle, s.as_ref());
            }
            ObjectPayload::DimStyle(d) => {
                dimstyles.insert(rec.handle, d.as_ref());
            }
            ObjectPayload::Slice(any) => {
                if let Some(f) = any.downcast_ref::<FieldData>() {
                    fields.insert(rec.handle, f);
                } else if let Some(ms) = any.downcast_ref::<MleaderStyleData>() {
                    mleaderstyles.insert(rec.handle, ms);
                } else if let Some(ts) = any.downcast_ref::<TableStyleData>() {
                    tablestyles.insert(rec.handle, ts);
                } else if let Some(da) = any.downcast_ref::<DimAssocData>() {
                    if da.dimension_handle != 0 {
                        dimassocs.entry(da.dimension_handle).or_default().push(da);
                    }
                }
            }
            _ => {}
        }
    }

    let mut style_ttf = HashMap::new();
    for rec in &db.objects {
        if matches!(rec.payload, ObjectPayload::Style(_)) {
            if let Some(ttf) = text::extract_style_ttf(rec, db, &app_names) {
                style_ttf.insert(rec.handle, ttf);
            }
        }
    }

    let existing_bodies: HashSet<BodyId> =
        ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
    let layer_index: HashMap<LayerId, usize> = ir
        .model
        .presentation_layers
        .iter()
        .enumerate()
        .map(|(i, l)| (l.id.clone(), i))
        .collect();

    let def_index = crate::owners::DefinitionIndex::build(db, display_only);

    let nctx = NotesContext {
        db,
        scale,
        app_names,
        styles,
        style_ttf,
        dimstyles,
        fields,
        mleaderstyles,
        tablestyles,
        dimassocs,
        existing_bodies,
        layer_index,
        def_index,
    };

    let mut unread_tolerance = Vec::new();
    for rec in &db.objects {
        // Do not emit annotations inside anonymous `*D...` (dimension) or `*T...` (table) blocks twice.
        if let Some(owner) = rec.common.owner() {
            if display_only.contains(&owner) {
                continue;
            }
        }
        // Detect revision clouds stored via `RevcloudProps` extended data on `LWPOLYLINE`.
        if rec.type_code == 0x4D {
            check_revcloud_xdata(rec, &nctx, ir);
            continue;
        }
        let ObjectPayload::Slice(any) = &rec.payload else {
            continue;
        };
        if let Some(t) = any.downcast_ref::<TextData>() {
            text::emit_text(rec, t, &nctx, ir);
        } else if let Some(m) = any.downcast_ref::<MtextData>() {
            text::emit_mtext(rec, m, &nctx, ir);
        } else if let Some(r) = any.downcast_ref::<RtextData>() {
            text::emit_rtext(rec, r, &nctx, ir);
        } else if let Some(a) = any.downcast_ref::<ArcAlignedTextData>() {
            text::emit_arcalignedtext(rec, a, &nctx, ir);
        } else if let Some(d) = any.downcast_ref::<DimensionData>() {
            dimensions::emit_dimension(rec, d, &nctx, ir, losses);
        } else if let Some(l) = any.downcast_ref::<LeaderData>() {
            leaders::emit_leader(rec, l, &nctx, ir);
        } else if let Some(ml) = any.downcast_ref::<MultileaderData>() {
            leaders::emit_multileader(rec, ml, &nctx, ir);
        } else if let Some(tol) = any.downcast_ref::<ToleranceData>() {
            unread_tolerance.extend(leaders::emit_tolerance(rec, tol, &nctx, ir));
        } else if let Some(tbl) = any.downcast_ref::<TableData>() {
            tables::emit_table(rec, tbl, &nctx, ir);
        }
    }
    if !unread_tolerance.is_empty() {
        losses.push(DwgLossCode::MetadataUnreadable.note(format!(
            "tolerance frame symbols and values not read: {}",
            unread_tolerance.join(", ")
        )));
    }
}

fn check_revcloud_xdata(rec: &ObjectRecord, nctx: &NotesContext<'_>, ir: &mut CadIr) {
    let eed = match &rec.common {
        CommonData::Entity(e) => &e.eed,
        CommonData::Object(o) => &o.eed,
    };
    let Some(ver) = nctx.db.version else {
        return;
    };
    for chunk in eed {
        let app_h = chunk.app_handle.resolve(rec.handle);
        let Some(app_name) = nctx.app_names.get(&app_h) else {
            continue;
        };
        if !app_name.eq_ignore_ascii_case("RevcloudProps") {
            continue;
        }
        let items = eed_items(&chunk.bytes, ver, nctx.db.codepage);
        let body_id = ids::body_id(rec.key);
        let targets = if nctx.existing_bodies.contains(&body_id) {
            vec![InstanceTarget::new(cadmpeg_ir::pmi::PmiTarget::Body {
                body: body_id,
            })]
        } else {
            owner_targets(rec, nctx)
        };
        let mut ann = cadmpeg_ir::pmi::PmiAnnotation::new(
            ids::pmi_id("revcloud", rec.key),
            targets,
            cadmpeg_ir::pmi::PmiDefinition::Note {
                text: "Revision cloud".to_owned(),
            },
        );
        ann.name = Some("REVCLOUD".to_owned());
        for (idx, item) in items.iter().enumerate() {
            let opt = match item {
                EedItem::Int16(v) => Some(NativeOption::Integer(
                    cadmpeg_ir::design::dimension::Dimension::Literal(i64::from(*v)),
                )),
                EedItem::Int32(v) => Some(NativeOption::Integer(
                    cadmpeg_ir::design::dimension::Dimension::Literal(i64::from(*v)),
                )),
                EedItem::Real(v) => cadmpeg_ir::scalar::FiniteReal::new(*v).map(|r| {
                    NativeOption::Real(cadmpeg_ir::design::dimension::Dimension::Literal(r))
                }),
                EedItem::String(s) => Some(NativeOption::text(s.clone())),
                _ => None,
            };
            if let Some(v) = opt {
                insert_opt(&mut ann.source_settings, &format!("dwg:revcloud_{idx}"), v);
            }
        }
        attach_to_layer(rec, &ann.id.clone(), nctx, ir);
        ir.model.pmi.push(ann);
    }
}
