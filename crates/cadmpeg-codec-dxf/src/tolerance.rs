// SPDX-License-Identifier: Apache-2.0
//! Parser and neutral PMI lowering for DXF `TOLERANCE` (GD&T feature control
//! frame) entities using the standard `AutoCAD` `{\Fgdt;...}` + `%%v` syntax.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::{CodecName, NativeName};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::ids::{PmiId, ProductDefinitionId};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, Placement, PmiAnnotation, PmiDefinition, PmiMagnitude,
    PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm,
};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::dialect;
use crate::space;

/// Upper bound on rows parsed from one composite `TOLERANCE` frame.
// resource-cap: MAX_TOLERANCE_ROWS = 1
const MAX_TOLERANCE_ROWS: usize = 16;
/// Upper bound on datum compartments parsed from one `TOLERANCE` row.
// resource-cap: MAX_TOLERANCE_DATUMS = 1
const MAX_TOLERANCE_DATUMS: usize = 16;

/// One parsed datum token inside a feature control frame compartment.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedDatumRef {
    pub(crate) identifier: String,
    pub(crate) precedence: u32,
    pub(crate) modifiers: Vec<DatumModifier>,
}

/// One parsed row of a single-row or composite `TOLERANCE` feature control frame.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedToleranceRow {
    pub(crate) kind: GeometricToleranceKind,
    pub(crate) zone_form: Option<ToleranceZoneForm>,
    pub(crate) magnitude: Option<f64>,
    pub(crate) modifiers: Vec<ToleranceModifier>,
    pub(crate) datums: Vec<ParsedDatumRef>,
}

/// Outcome of parsing a DXF `TOLERANCE` group `1` string.
#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedToleranceFrame {
    pub(crate) rows: Vec<ParsedToleranceRow>,
    pub(crate) unrecognized_symbols: Vec<String>,
    pub(crate) malformed: bool,
}

/// Tokenized unit within a feature control frame compartment.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Gdt(char),
    Text(String),
}

fn dxf_codec_id() -> cadmpeg_core::text::CodecId {
    cadmpeg_ir::codec_id!(dialect::registry_ids::FORMAT)
}

fn native_rfs_tol_modifier() -> ToleranceModifier {
    ToleranceModifier::Native(NativeName::text(
        dxf_codec_id(),
        cadmpeg_core::nonblank_const!("rfs"),
    ))
}

fn native_rfs_datum_modifier() -> DatumModifier {
    DatumModifier::Native(NativeName::text(
        dxf_codec_id(),
        cadmpeg_core::nonblank_const!("rfs"),
    ))
}

/// Parses an `AutoCAD` DXF `TOLERANCE` string (`1`) into structured GD&T rows.
pub(crate) fn parse_tolerance_string(raw: &str) -> ParsedToleranceFrame {
    let mut out = ParsedToleranceFrame::default();
    let normalized = raw
        .replace("\r\n", "\n")
        .replace("\\P", "\n")
        .replace("\\p", "\n")
        .replace("^J", "\n");
    for row_str in normalized.split('\n') {
        let trimmed = row_str.trim();
        if trimmed.is_empty() {
            continue;
        }
        if out.rows.len() >= MAX_TOLERANCE_ROWS {
            out.malformed = true;
            break;
        }
        match parse_row(trimmed, &mut out.unrecognized_symbols) {
            Some(row) => out.rows.push(row),
            None => out.malformed = true,
        }
    }
    if out.rows.is_empty() {
        out.malformed = true;
    }
    out
}

fn parse_row(row: &str, unrecognized: &mut Vec<String>) -> Option<ParsedToleranceRow> {
    let compartments = split_compartments(row);
    let first = compartments.first()?.trim();
    let kind = parse_characteristic(first, unrecognized)?;

    let mut zone_form: Option<ToleranceZoneForm> = None;
    let mut magnitude: Option<f64> = None;
    let mut modifiers = Vec::new();
    let mut datum_start = 1_usize;

    if let Some(comp) = compartments.get(1) {
        parse_zone_compartment(
            comp,
            &mut zone_form,
            &mut magnitude,
            &mut modifiers,
            unrecognized,
        );
        datum_start = 2;
    }

    let mut datums = Vec::new();
    let mut precedence = 1_u32;
    for comp in compartments.iter().skip(datum_start) {
        let trimmed = comp.trim();
        if trimmed.is_empty() {
            continue;
        }
        if datums.len() >= MAX_TOLERANCE_DATUMS {
            break;
        }
        let added = parse_datum_compartment(trimmed, precedence, &mut datums, unrecognized);
        if added {
            if let Some(next_p) = precedence.checked_add(1) {
                precedence = next_p;
            }
        }
    }

    Some(ParsedToleranceRow {
        kind,
        zone_form,
        magnitude,
        modifiers,
        datums,
    })
}

/// Splits a row on `%%v` / `%%V` compartment delimiters.
fn split_compartments(row: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = row.as_bytes();
    let mut start = 0_usize;
    let mut i = 0_usize;
    while let Some(rest) = bytes.get(i..) {
        if rest.starts_with(b"%%v") || rest.starts_with(b"%%V") {
            if let Some(slice) = row.get(start..i) {
                parts.push(slice);
            }
            i = i.checked_add(3).unwrap_or(bytes.len());
            start = i;
            continue;
        }
        if rest.is_empty() {
            break;
        }
        i = i.checked_add(1).unwrap_or(bytes.len());
    }
    if let Some(tail) = row.get(start..) {
        parts.push(tail);
    }
    parts
}

/// Tokenizes `{\Fgdt;...}` / `\Fgdt;...` spans alongside plain text.
fn tokenize_compartment(comp: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut chars = comp.chars().peekable();
    let mut text = String::new();
    let mut in_gdt_brace: Option<usize> = None;
    let mut brace_depth = 0_usize;

    let flush_text = |buf: &mut String, out: &mut Vec<Token>| {
        if !buf.is_empty() {
            out.push(Token::Text(std::mem::take(buf)));
        }
    };

    while let Some(ch) = chars.next() {
        if ch == '{' {
            if let Some(next) = brace_depth.checked_add(1) {
                brace_depth = next;
            }
            continue;
        }
        if ch == '}' {
            if in_gdt_brace == Some(brace_depth) {
                in_gdt_brace = None;
            }
            if let Some(next) = brace_depth.checked_sub(1) {
                brace_depth = next;
            }
            continue;
        }
        if ch == '\\' {
            if matches!(chars.peek().copied(), Some('F' | 'f')) {
                chars.next();
                let mut font = String::new();
                for next in chars.by_ref() {
                    if next == ';' {
                        break;
                    }
                    font.push(next);
                }
                let base_font = font.split('|').next().unwrap_or("").trim();
                if base_font.eq_ignore_ascii_case("gdt") {
                    flush_text(&mut text, &mut tokens);
                    in_gdt_brace = Some(brace_depth);
                }
                continue;
            }
            if let Some(next) = chars.peek().copied() {
                if matches!(next, 'C' | 'H' | 'W' | 'Q' | 'A' | 'T') {
                    chars.next();
                    for c in chars.by_ref() {
                        if c == ';' {
                            break;
                        }
                    }
                    continue;
                }
            }
        }
        if ch == '%' && chars.peek() == Some(&'%') {
            let mut probe = chars.clone();
            probe.next();
            if matches!(probe.peek().copied(), Some('c' | 'C')) {
                chars.next();
                chars.next();
                flush_text(&mut text, &mut tokens);
                tokens.push(Token::Gdt('n'));
                continue;
            }
        }
        if in_gdt_brace == Some(brace_depth) {
            if ch.is_ascii_alphabetic() {
                tokens.push(Token::Gdt(ch.to_ascii_lowercase()));
            } else if !ch.is_whitespace() {
                text.push(ch);
                flush_text(&mut text, &mut tokens);
            }
        } else {
            text.push(ch);
        }
    }
    flush_text(&mut text, &mut tokens);
    tokens
}

fn map_gdt_characteristic(sym: char) -> Option<GeometricToleranceKind> {
    match sym.to_ascii_lowercase() {
        'a' => Some(GeometricToleranceKind::Angularity),
        'b' => Some(GeometricToleranceKind::Perpendicularity),
        'c' => Some(GeometricToleranceKind::Flatness),
        'd' => Some(GeometricToleranceKind::SurfaceProfile),
        'e' => Some(GeometricToleranceKind::Roundness),
        'f' => Some(GeometricToleranceKind::Parallelism),
        'g' => Some(GeometricToleranceKind::Cylindricity),
        'h' => Some(GeometricToleranceKind::CircularRunout),
        'i' => Some(GeometricToleranceKind::Symmetry),
        'j' => Some(GeometricToleranceKind::Position),
        'k' => Some(GeometricToleranceKind::LineProfile),
        'r' => Some(GeometricToleranceKind::Concentricity),
        't' => Some(GeometricToleranceKind::TotalRunout),
        'u' => Some(GeometricToleranceKind::Straightness),
        _ => None,
    }
}

fn map_unicode_characteristic(ch: char) -> Option<GeometricToleranceKind> {
    match ch {
        '\u{2312}' => Some(GeometricToleranceKind::LineProfile),
        '\u{2313}' => Some(GeometricToleranceKind::SurfaceProfile),
        '\u{2316}' => Some(GeometricToleranceKind::Position),
        '\u{232D}' => Some(GeometricToleranceKind::Cylindricity),
        '\u{232E}' => Some(GeometricToleranceKind::CircularRunout),
        '\u{232F}' => Some(GeometricToleranceKind::Symmetry),
        '\u{2330}' => Some(GeometricToleranceKind::TotalRunout),
        '\u{23E4}' => Some(GeometricToleranceKind::Straightness),
        '\u{23E5}' => Some(GeometricToleranceKind::Flatness),
        '\u{25CB}' => Some(GeometricToleranceKind::Roundness),
        '\u{25CE}' => Some(GeometricToleranceKind::Concentricity),
        '\u{2220}' => Some(GeometricToleranceKind::Angularity),
        '\u{22A5}' => Some(GeometricToleranceKind::Perpendicularity),
        '\u{2225}' => Some(GeometricToleranceKind::Parallelism),
        _ => None,
    }
}

fn parse_characteristic(
    comp: &str,
    unrecognized: &mut Vec<String>,
) -> Option<GeometricToleranceKind> {
    let tokens = tokenize_compartment(comp);
    for tok in tokens {
        match tok {
            Token::Gdt(sym) => {
                if let Some(kind) = map_gdt_characteristic(sym) {
                    return Some(kind);
                }
                unrecognized.push(format!("characteristic:{sym}"));
            }
            Token::Text(t) => {
                for ch in t.chars() {
                    if let Some(kind) = map_unicode_characteristic(ch) {
                        return Some(kind);
                    }
                }
            }
        }
    }
    None
}

fn parse_zone_compartment(
    comp: &str,
    zone_form: &mut Option<ToleranceZoneForm>,
    magnitude: &mut Option<f64>,
    modifiers: &mut Vec<ToleranceModifier>,
    unrecognized: &mut Vec<String>,
) {
    let tokens = tokenize_compartment(comp);
    let mut saw_spherical = false;
    for tok in tokens {
        match tok {
            Token::Gdt(sym) => match sym {
                'n' => {
                    *zone_form = Some(if saw_spherical {
                        ToleranceZoneForm::Spherical
                    } else {
                        ToleranceZoneForm::CylindricalOrCircular
                    });
                    saw_spherical = false;
                }
                'm' => modifiers.push(ToleranceModifier::MaximumMaterialRequirement),
                'l' => modifiers.push(ToleranceModifier::LeastMaterialRequirement),
                's' => modifiers.push(native_rfs_tol_modifier()),
                'p' => modifiers.push(ToleranceModifier::ProjectedZone { length: None }),
                'f' => modifiers.push(ToleranceModifier::FreeState),
                't' => modifiers.push(ToleranceModifier::TangentPlane),
                other => unrecognized.push(format!("zone:{other}")),
            },
            Token::Text(t) => {
                let s = t.trim();
                if s.is_empty() {
                    continue;
                }
                if s.ends_with('S') || s.ends_with('s') {
                    saw_spherical = true;
                }
                if s.contains('\u{2205}') || s.contains('\u{00D8}') || s.contains('\u{00F8}') {
                    *zone_form = Some(if saw_spherical || s.contains('S') {
                        ToleranceZoneForm::Spherical
                    } else {
                        ToleranceZoneForm::CylindricalOrCircular
                    });
                    saw_spherical = false;
                }
                if magnitude.is_none() {
                    *magnitude = extract_leading_nonneg_f64(s);
                }
            }
        }
    }
}

fn extract_leading_nonneg_f64(text: &str) -> Option<f64> {
    let mut buf = String::new();
    let mut started = false;
    for ch in text.chars() {
        if ch.is_ascii_digit() || ch == '.' || (ch == '+' && !started) {
            started = true;
            buf.push(ch);
        } else if started {
            break;
        }
    }
    if buf.is_empty() || buf == "." || buf == "+" {
        return None;
    }
    let val = buf.parse::<f64>().ok()?;
    (val.is_finite() && val >= 0.0).then_some(val)
}

fn parse_datum_compartment(
    comp: &str,
    precedence: u32,
    out: &mut Vec<ParsedDatumRef>,
    unrecognized: &mut Vec<String>,
) -> bool {
    let tokens = tokenize_compartment(comp);
    let mut current_id = String::new();
    let mut current_mods: Vec<DatumModifier> = Vec::new();
    let mut added_any = false;

    let flush = |id: &mut String,
                 mods: &mut Vec<DatumModifier>,
                 out: &mut Vec<ParsedDatumRef>,
                 added: &mut bool| {
        let trimmed = id.trim();
        if !trimmed.is_empty() && out.len() < MAX_TOLERANCE_DATUMS {
            out.push(ParsedDatumRef {
                identifier: trimmed.to_owned(),
                precedence,
                modifiers: std::mem::take(mods),
            });
            *added = true;
        } else {
            mods.clear();
        }
        id.clear();
    };

    for tok in tokens {
        match tok {
            Token::Gdt(sym) => match sym {
                'm' => current_mods.push(DatumModifier::MaximumMaterialRequirement),
                'l' => current_mods.push(DatumModifier::LeastMaterialRequirement),
                's' => current_mods.push(native_rfs_datum_modifier()),
                'f' => current_mods.push(DatumModifier::FreeState),
                'p' => current_mods.push(DatumModifier::Plane),
                other => unrecognized.push(format!("datum:{other}")),
            },
            Token::Text(t) => {
                for ch in t.chars() {
                    if ch == '-' {
                        flush(&mut current_id, &mut current_mods, out, &mut added_any);
                    } else if ch.is_ascii_alphanumeric() {
                        current_id.push(ch);
                    }
                }
            }
        }
    }
    flush(&mut current_id, &mut current_mods, out, &mut added_any);
    added_any
}

/// Builds a rigid placement transform from `ins_pt`, `extrusion`, and optional
/// `x_axis_dir` (`11/21/31`), all scaled to canonical millimetres.
pub(crate) fn tolerance_placement_transform(
    ins_pt: [f64; 3],
    extrusion: [f64; 3],
    x_axis_dir: Option<[f64; 3]>,
    mm_per_unit: f64,
) -> Option<Transform> {
    let origin = space::wcs_to_mm(ins_pt, mm_per_unit)?;
    let (def_ax, _def_ay, az) = space::arbitrary_axis_frame(extrusion)?;
    let ax = if let Some(xdir) = x_axis_dir {
        if let Some(xn) = space::normalize(xdir) {
            let dot = xn[0] * az[0] + xn[1] * az[1] + xn[2] * az[2];
            space::normalize([
                xn[0] - dot * az[0],
                xn[1] - dot * az[1],
                xn[2] - dot * az[2],
            ])
            .unwrap_or(def_ax)
        } else {
            def_ax
        }
    } else {
        def_ax
    };
    let ay = space::normalize(space::cross(az, ax))?;
    Transform::affine([
        [ax[0], ay[0], az[0], origin[0]],
        [ax[1], ay[1], az[1], origin[1]],
        [ax[2], ay[2], az[2], origin[2]],
    ])
}

/// Inputs required to lower one `TOLERANCE` entity into neutral `cadmpeg-ir` PMI.
pub(crate) struct ToleranceLowerInput<'a> {
    pub(crate) def_id: &'a ProductDefinitionId,
    pub(crate) dim_style: Option<&'a str>,
    pub(crate) ins_pt: [f64; 3],
    pub(crate) text: &'a str,
    pub(crate) x_axis_dir: Option<[f64; 3]>,
    pub(crate) extrusion: [f64; 3],
    pub(crate) mm_per_unit: f64,
}

/// Counters updated while lowering `TOLERANCE` entities.
pub(crate) struct ToleranceLowerSink<'a> {
    pub(crate) ctx: &'a DecodeContext<'a>,
    pub(crate) ir: &'a mut CadIr,
    pub(crate) next_pmi: &'a mut usize,
    pub(crate) datum_ids: &'a mut BTreeMap<(String, String), PmiId>,
    pub(crate) unrecognized_count: &'a mut usize,
    pub(crate) malformed_count: &'a mut usize,
    pub(crate) layer_items: &'a mut Vec<PresentationItem>,
}

fn alloc_pmi_id(next_pmi: &mut usize) -> Result<PmiId, CodecError> {
    let idx = *next_pmi;
    *next_pmi = next_pmi
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("DXF PMI id overflow".to_owned()))?;
    PmiId::mint(format!("dxf:model:pmi#{idx}"))
        .map_err(|e| CodecError::Malformed(format!("invalid pmi id: {e}")))
}

fn bump(counter: &mut usize) {
    if let Some(next) = counter.checked_add(1) {
        *counter = next;
    }
}

/// Lowers one parsed DXF `TOLERANCE` entity into semantic GD&T PMI records plus
/// a linked presentation annotation carrying placement.
pub(crate) fn lower_tolerance(
    input: &ToleranceLowerInput<'_>,
    sink: &mut ToleranceLowerSink<'_>,
) -> Result<(), CodecError> {
    let parsed = parse_tolerance_string(input.text);
    if !parsed.unrecognized_symbols.is_empty() {
        bump(sink.unrecognized_count);
    }
    if parsed.malformed {
        bump(sink.malformed_count);
    }
    let placement = tolerance_placement_transform(
        input.ins_pt,
        input.extrusion,
        input.x_axis_dir,
        input.mm_per_unit,
    )
    .map(Placement::plane);

    let mut semantic_ids: Vec<PmiId> = Vec::new();
    let mut first_row: Option<(PmiId, GeometricToleranceKind)> = None;

    for row in &parsed.rows {
        let mut datum_refs = Vec::new();
        for d in &row.datums {
            let key = (input.def_id.as_str().to_owned(), d.identifier.clone());
            let datum_id = if let Some(existing) = sink.datum_ids.get(&key) {
                existing.clone()
            } else {
                let id = alloc_pmi_id(sink.next_pmi)?;
                let mut ann = PmiAnnotation::new(
                    id.clone(),
                    vec![PmiTarget::Product {
                        product: input.def_id.clone(),
                    }
                    .into()],
                    PmiDefinition::Datum {
                        identification: NonBlankString::new(d.identifier.clone()),
                    },
                );
                ann.name = Some(format!("DATUM_{}", d.identifier));
                sink.ctx.charge_entities(1, "DXF tolerance datum")?;
                sink.ir.model.pmi.push(ann);
                sink.layer_items.push(PresentationItem::Pmi {
                    annotation: id.clone(),
                });
                sink.datum_ids.insert(key, id.clone());
                id
            };
            if let Some(prec) = NonZeroU32::new(d.precedence) {
                let mut dref = DatumReference::new(datum_id, prec);
                dref.modifiers.clone_from(&d.modifiers);
                datum_refs.push(dref);
            }
        }

        let datum_system = if datum_refs.is_empty() {
            None
        } else {
            let ds_id = alloc_pmi_id(sink.next_pmi)?;
            let mut ds_ann = PmiAnnotation::new(
                ds_id.clone(),
                vec![PmiTarget::Product {
                    product: input.def_id.clone(),
                }
                .into()],
                PmiDefinition::DatumSystem {
                    references: datum_refs,
                },
            );
            ds_ann.name = Some("DATUM_SYSTEM".to_owned());
            sink.ctx.charge_entities(1, "DXF datum system")?;
            sink.ir.model.pmi.push(ds_ann);
            sink.layer_items.push(PresentationItem::Pmi {
                annotation: ds_id.clone(),
            });
            Some(ds_id)
        };

        let magnitude = row
            .magnitude
            .and_then(|v| PmiValue::new(v * input.mm_per_unit, PmiQuantity::Length))
            .and_then(PmiMagnitude::new);
        let zones = row
            .zone_form
            .clone()
            .map(|form| vec![ToleranceZone::new(form)])
            .unwrap_or_default();
        let composite_of = first_row
            .as_ref()
            .filter(|(_, parent_kind)| parent_kind == &row.kind)
            .map(|(parent_id, _)| parent_id.clone());

        let gt_id = alloc_pmi_id(sink.next_pmi)?;
        let mut gt_ann = PmiAnnotation::new(
            gt_id.clone(),
            vec![PmiTarget::Product {
                product: input.def_id.clone(),
            }
            .into()],
            PmiDefinition::GeometricTolerance {
                tolerance: row.kind.clone(),
                magnitude,
                defined_unit: None,
                defined_area_unit: None,
                defined_area_second_unit: None,
                datum_system,
                modifiers: row.modifiers.clone(),
                displacement: None,
                maximum_upper: None,
                composite_of,
                zones,
            },
        );
        gt_ann.name = Some("TOLERANCE".to_owned());
        if let Some(style) = input.dim_style {
            if let Ok(name) = CodecName::try_from("dxf:dimstyle".to_owned()) {
                gt_ann
                    .source_settings
                    .insert(name, NativeOption::text(style.to_owned()));
            }
        }
        sink.ctx.charge_entities(1, "DXF geometric tolerance")?;
        sink.ir.model.pmi.push(gt_ann);
        sink.layer_items.push(PresentationItem::Pmi {
            annotation: gt_id.clone(),
        });
        if first_row.is_none() {
            first_row = Some((gt_id.clone(), row.kind.clone()));
        }
        semantic_ids.push(gt_id);
    }

    if placement.is_some() || !input.text.is_empty() {
        let pres_id = alloc_pmi_id(sink.next_pmi)?;
        let mut pres = Presentation::new(
            (!input.text.is_empty()).then(|| input.text.to_owned()),
            placement,
            semantic_ids,
        );
        pres.form = Some(PresentationForm::Symbol);
        let mut pres_ann = PmiAnnotation::new(
            pres_id.clone(),
            vec![PmiTarget::Product {
                product: input.def_id.clone(),
            }
            .into()],
            PmiDefinition::Presentation(pres),
        );
        pres_ann.name = Some("TOLERANCE_FRAME".to_owned());
        sink.ctx.charge_entities(1, "DXF tolerance frame")?;
        sink.ir.model.pmi.push(pres_ann);
        sink.layer_items.push(PresentationItem::Pmi {
            annotation: pres_id,
        });
    }
    Ok(())
}
