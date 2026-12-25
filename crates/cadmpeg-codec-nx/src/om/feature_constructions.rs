// SPDX-License-Identifier: Apache-2.0
//! Cross-section OM feature-construction decoders.
//!
//! Resolves feature-history payloads through the section's `ExtLinkTable` into
//! `model` objects (`UGS::DIRR`, `UGS::AXIS`, `DatumPlane`, sketch curves) and
//! `expressions` objects (`UGS::EXP_expression` names and constant scalars).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::find;
use cadmpeg_ir::design::construction::{AxisValue, PlaneValue};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, Tolerances, UnitVector3};

use super::model_objects::{
    parse_axis_object, parse_datum_plane, parse_direction_vector, parse_section_sketch_refs,
    read_om_scalar, ExpressionObjectTable, ExtLinkTable, ModelObjectTable,
};
use super::reference_index::PayloadIndexToken;
use super::scalar::ShiftedBinary64;
use super::TypeDefinition;

const STD_FEATURE_HEADER: [u8; 4] = [0x00, 0x00, 0x01, 0x00];
const EXTRUDE_LIMITS_MARKER: [u8; 3] = [0x00, 0x03, 0x00];
const EXTRUDE_LIMIT_END_TAIL: [u8; 3] = [0x00, 0x00, 0x02];
const BOOLEAN_COMPONENT_MARKER: [u8; 5] = [0xe0, 0x7f, 0xff, 0xff, 0xff];
const BOOLEAN_MODE_SUFFIX: [u8; 8] = [0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x01, 0x00];
const BLEND_RADIUS_SUFFIX: [u8; 8] = [0xff, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00];
const REVOLVE_ANGLES_PREFIX: [u8; 4] = [0x01, 0x00, 0x00, 0x00];
const REVOLVE_AXIS_GAP: [u8; 3] = [0xff, 0xff, 0xff];
const ORTHONORMAL_TOLERANCE: f64 = 1.0e-4;

/// Feature-level Boolean mode decoded from `UGS::ModlUtils::BooleanComponent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureBooleanMode {
    Create,
    Unite,
    Subtract,
    Intersect,
}

/// One side of a non-symmetric `EXTRUDE` limit pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedExtrudeLimit {
    Distance(String),
    ThroughAll,
    Next,
}

/// Parametric limit form of an `EXTRUDE` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedExtrudeLimits {
    Between {
        start: ResolvedExtrudeLimit,
        end: ResolvedExtrudeLimit,
    },
    SymmetricTotal(String),
}

/// Cross-section OM operands resolved for an `EXTRUDE` operation.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ResolvedExtrude {
    pub(crate) sketch_label_offset: Option<u64>,
    pub(crate) direction: Option<UnitVector3>,
    pub(crate) limits: Option<ResolvedExtrudeLimits>,
    pub(crate) boolean: Option<FeatureBooleanMode>,
}

impl ResolvedExtrude {
    pub(crate) fn is_empty(&self) -> bool {
        self.sketch_label_offset.is_none()
            && self.direction.is_none()
            && self.limits.is_none()
            && self.boolean.is_none()
    }
}

/// Cross-section OM operands resolved for a revolved `SWP104` operation.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ResolvedRevolve {
    pub(crate) sketch_label_offset: Option<u64>,
    pub(crate) axis: Option<AxisValue>,
    pub(crate) start_angle_expression: Option<String>,
    pub(crate) end_angle_expression: Option<String>,
    pub(crate) boolean: Option<FeatureBooleanMode>,
}

impl ResolvedRevolve {
    pub(crate) fn is_empty(&self) -> bool {
        self.sketch_label_offset.is_none()
            && self.axis.is_none()
            && self.start_angle_expression.is_none()
            && self.end_angle_expression.is_none()
            && self.boolean.is_none()
    }
}

/// Cross-section OM operands resolved for a `SWP104` tube (`UGS::SWEEP_cable_parms`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedTube {
    pub(crate) outer_diameter_expression: String,
    pub(crate) inner_diameter_expression: Option<String>,
    pub(crate) boolean: Option<FeatureBooleanMode>,
}

/// Cross-section OM constant-radius expression resolved for a `BLEND` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedBlend {
    pub(crate) radius_expression: String,
}

/// Cross-section OM size expressions resolved for a `CHAMFER` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ResolvedChamfer {
    Symmetric(String),
    Asymmetric { first: String, second: String },
    OffsetAndAngle { distance: String, angle: String },
}

/// Cross-section OM thickness expression resolved for a `SHELL` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedShell {
    pub(crate) thickness_expression: String,
}

/// Cross-section OM operands resolved for a `DRAFT` operation.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct ResolvedDraft {
    pub(crate) angle_expression: Option<String>,
    pub(crate) pull: Option<UnitVector3>,
    pub(crate) neutral: Option<PlaneValue>,
}

impl ResolvedDraft {
    pub(crate) fn is_empty(&self) -> bool {
        self.angle_expression.is_none() && self.pull.is_none() && self.neutral.is_none()
    }
}

/// Cross-section OM mirror plane resolved for a `Mirror Feature` operation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedMirror {
    pub(crate) plane: PlaneValue,
}

/// Cross-section OM operands resolved for a `CYLINDER` operation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedCylinder {
    pub(crate) origin: FinitePoint3,
    pub(crate) axis: UnitVector3,
    pub(crate) diameter_expression: String,
    pub(crate) height_expression: String,
}

fn class_name<'a>(types: &[TypeDefinition<'a>], ordinal: u8) -> Option<&'a str> {
    let idx = usize::from(ordinal).checked_sub(1)?;
    types.get(idx).map(|def| def.name)
}

fn resolve_unique_model<T>(
    tables: &[ModelObjectTable<'_>],
    oid: u32,
    mut decode: impl FnMut(&ModelObjectTable<'_>, usize) -> Option<T>,
) -> Option<T> {
    let mut found = None;
    for table in tables {
        let Some(index) = table.index_by_oid(oid) else {
            continue;
        };
        if let Some(value) = decode(table, index) {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

fn resolve_expression_name<'a>(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'a>],
) -> Option<&'a str> {
    let link = ext_links.get(ref_index)?;
    let mut found = None;
    for table in exp_tables {
        let Some(idx) = table.index_by_oid(link.object_id) else {
            continue;
        };
        if let Some(name) = table.expression_name(idx) {
            if found.is_some() {
                return None;
            }
            found = Some(name);
        }
    }
    found
}

fn resolve_constant_scalar(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<f64> {
    let link = ext_links.get(ref_index)?;
    let mut found = None;
    for table in exp_tables {
        let Some(idx) = table.index_by_oid(link.object_id) else {
            continue;
        };
        if let Some(value) = table.constant_scalar(idx) {
            if found.is_some() {
                return None;
            }
            found = Some(value);
        }
    }
    found
}

fn iter_payload_refs(payload: &[u8]) -> Vec<(usize, PayloadIndexToken)> {
    let mut refs = Vec::new();
    let mut at = 0;
    while at < payload.len() {
        if let Some(token) = PayloadIndexToken::read(&payload[at..]) {
            refs.push((at, token));
            at += token.raw().len();
        } else {
            at += 1;
        }
    }
    refs
}

/// Decodes the feature Boolean mode from `UGS::ModlUtils::BooleanComponent`
/// (`e0 7f ff ff ff 01 ... <mode> 01 00 00 01 00 01 01 00`).
pub(crate) fn parse_boolean_component_mode(payload: &[u8]) -> Option<FeatureBooleanMode> {
    let bp = find(payload, &BOOLEAN_COMPONENT_MARKER)?;
    let after = bp + BOOLEAN_COMPONENT_MARKER.len();
    if payload.get(after) != Some(&0x01) {
        return None;
    }
    let window = payload.get(after..payload.len().min(after + 48))?;
    let has_target = matches!(window.get(1..4), Some([0x01 | 0x00, 0x01, 0x02]));
    let sp = find(window, &BOOLEAN_MODE_SUFFIX)?;
    if sp < 1 {
        return None;
    }
    match window[sp - 1] {
        0x01 if !has_target => Some(FeatureBooleanMode::Create),
        0x02 if has_target => Some(FeatureBooleanMode::Unite),
        0x03 if has_target => Some(FeatureBooleanMode::Subtract),
        0x04 if has_target => Some(FeatureBooleanMode::Intersect),
        _ => None,
    }
}

/// Decodes `EXTRUDE` limits, direction vector, owning sketch link, and Boolean
/// mode from the operation payload and cross-section OM tables.
pub(crate) fn parse_extrude_construction(
    payload: &[u8],
    types: &[TypeDefinition<'_>],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    exp_tables: &[ExpressionObjectTable<'_>],
    curve_oid_to_sketch: &BTreeMap<u32, u64>,
) -> ResolvedExtrude {
    let mut out = ResolvedExtrude::default();
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return out;
    }

    // Limits block at offset 21: `00 03 00 <limits_cls> <sub_cls> ...`
    if payload.get(21..24) == Some(&EXTRUDE_LIMITS_MARKER) {
        if let Some(&lim_cls) = payload.get(24) {
            let lim_name = class_name(types, lim_cls);
            out.limits = parse_extrude_limits(payload, types, lim_name, ext_links, exp_tables);
        }
    }

    out.boolean = parse_boolean_component_mode(payload);

    let mut directions = Vec::new();
    let mut sketches = BTreeSet::new();
    for (_, token) in iter_payload_refs(payload) {
        let Some(link) = ext_links.get(token.value()) else {
            continue;
        };
        if let Some(&sketch_offset) = curve_oid_to_sketch.get(&link.object_id) {
            sketches.insert(sketch_offset);
        }
        if let Some(ref_oids) = resolve_unique_model(model_tables, link.object_id, |table, idx| {
            let refs = parse_section_sketch_refs(table, idx);
            (!refs.is_empty()).then_some(refs)
        }) {
            for oid in ref_oids {
                if let Some(&sketch_offset) = curve_oid_to_sketch.get(&oid) {
                    sketches.insert(sketch_offset);
                }
            }
        }
        if let Some(dir) = resolve_unique_model(model_tables, link.object_id, |table, idx| {
            let (bytes, _) = table.object(idx)?;
            parse_direction_vector(bytes)
        }) {
            if !directions.contains(&dir) {
                directions.push(dir);
            }
        }
    }
    if directions.len() == 1 {
        out.direction = directions.into_iter().next();
    }
    if sketches.len() == 1 {
        out.sketch_label_offset = sketches.into_iter().next();
    }
    out
}

fn skip_compact_u15(bytes: &[u8], at: usize) -> Option<usize> {
    let b0 = *bytes.get(at)?;
    if b0 < 0x80 {
        Some(at + 1)
    } else if b0 != 0xff && at + 1 < bytes.len() {
        Some(at + 2)
    } else {
        None
    }
}

fn parse_extrude_limit_item(
    payload: &[u8],
    at: usize,
    side: u8,
    types: &[TypeDefinition<'_>],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<(ResolvedExtrudeLimit, usize)> {
    let sub_cls = *payload.get(at)?;
    let sub_name = class_name(types, sub_cls);
    if matches!(sub_name, None | Some("UGS::SNAP_TO_distance"))
        && payload.get(at + 1..at + 5) == Some(&[0x01, 0x01, 0x00, side])
    {
        let token = PayloadIndexToken::read(payload.get(at + 5..)?)?;
        let after = at + 5 + token.raw().len();
        if payload.get(after) != Some(&0x01) {
            return None;
        }
        let name = resolve_expression_name(token.value(), ext_links, exp_tables)?;
        return Some((ResolvedExtrudeLimit::Distance(name.to_owned()), after + 1));
    }
    if sub_name == Some("UGS::SNAP_TO_thru_all")
        && payload.get(at + 1..at + 6) == Some(&[0x01, 0x01, 0x00, side, 0xff])
    {
        let next = skip_compact_u15(payload, at + 6)?;
        return Some((ResolvedExtrudeLimit::ThroughAll, next));
    }
    if sub_name == Some("UGS::SNAP_TO_thru_next")
        && payload.get(at + 1..at + 6) == Some(&[0x01, 0x0a, 0x00, side, 0xff])
    {
        let next = skip_compact_u15(payload, at + 6)?;
        return Some((ResolvedExtrudeLimit::Next, next));
    }
    None
}

fn parse_extrude_limits(
    payload: &[u8],
    types: &[TypeDefinition<'_>],
    lim_class: Option<&str>,
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<ResolvedExtrudeLimits> {
    let (start, after_start) =
        parse_extrude_limit_item(payload, 25, 0x01, types, ext_links, exp_tables)?;

    // Symmetric limit: `<start_distance> 00 00 02`
    if payload.get(after_start..after_start + 3) == Some(&EXTRUDE_LIMIT_END_TAIL) {
        if let ResolvedExtrudeLimit::Distance(name) = start {
            if matches!(lim_class, None | Some("UGS::LIMITS_SYMMETRIC")) {
                return Some(ResolvedExtrudeLimits::SymmetricTotal(name));
            }
        }
        return None;
    }

    // Non-symmetric limit: `<start_limit><end_limit> 00 00 02`
    if !matches!(lim_class, None | Some("UGS::LIMITS_NON_SYMMETRIC")) {
        return None;
    }
    let (end, after_end) =
        parse_extrude_limit_item(payload, after_start, 0x00, types, ext_links, exp_tables)?;
    (payload.get(after_end..after_end + 3) == Some(&EXTRUDE_LIMIT_END_TAIL))
        .then_some(ResolvedExtrudeLimits::Between { start, end })
}

/// Decodes a revolved `SWP104` operation (`UGS::SWEEP_revolved_parms_mbf`):
/// start/end angle expressions, `UGS::AXIS` origin+direction, profile sketch,
/// and Boolean mode.
pub(crate) fn parse_revolve_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    exp_tables: &[ExpressionObjectTable<'_>],
    curve_oid_to_sketch: &BTreeMap<u32, u64>,
) -> ResolvedRevolve {
    let mut out = ResolvedRevolve::default();
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return out;
    }
    out.boolean = parse_boolean_component_mode(payload);

    // Angle + axis frame: `01 00 00 00 <start_ref> <end_ref> ff ff ff <axis_ref>`
    let mut scan = 0;
    while scan + 12 <= payload.len() {
        let Some(rel) = find(&payload[scan..], &REVOLVE_ANGLES_PREFIX) else {
            break;
        };
        let pos = scan + rel;
        let start_at = pos + REVOLVE_ANGLES_PREFIX.len();
        if let Some(start_tok) = PayloadIndexToken::read(&payload[start_at..]) {
            let end_at = start_at + start_tok.raw().len();
            if let Some(end_tok) = PayloadIndexToken::read(payload.get(end_at..).unwrap_or(&[])) {
                let gap_at = end_at + end_tok.raw().len();
                if payload.get(gap_at..gap_at + 3) == Some(&REVOLVE_AXIS_GAP) {
                    let axis_at = gap_at + 3;
                    if let Some(axis_tok) =
                        PayloadIndexToken::read(payload.get(axis_at..).unwrap_or(&[]))
                    {
                        let axis = ext_links.get(axis_tok.value()).and_then(|link| {
                            resolve_unique_model(model_tables, link.object_id, |table, idx| {
                                let (bytes, _) = table.object(idx)?;
                                parse_axis_object(bytes)
                            })
                        });
                        let start_exp =
                            resolve_expression_name(start_tok.value(), ext_links, exp_tables);
                        let end_exp =
                            resolve_expression_name(end_tok.value(), ext_links, exp_tables);
                        if axis.is_some() || (start_exp.is_some() && end_exp.is_some()) {
                            out.axis = axis;
                            out.start_angle_expression = start_exp.map(str::to_owned);
                            out.end_angle_expression = end_exp.map(str::to_owned);
                            break;
                        }
                    }
                }
            }
        }
        scan = pos + 1;
    }

    let mut sketches = BTreeSet::new();
    for (_, token) in iter_payload_refs(payload) {
        if let Some(link) = ext_links.get(token.value()) {
            if let Some(&sketch_offset) = curve_oid_to_sketch.get(&link.object_id) {
                sketches.insert(sketch_offset);
            }
            if let Some(ref_oids) =
                resolve_unique_model(model_tables, link.object_id, |table, idx| {
                    let refs = parse_section_sketch_refs(table, idx);
                    (!refs.is_empty()).then_some(refs)
                })
            {
                for oid in ref_oids {
                    if let Some(&sketch_offset) = curve_oid_to_sketch.get(&oid) {
                        sketches.insert(sketch_offset);
                    }
                }
            }
        }
    }
    if sketches.len() == 1 {
        out.sketch_label_offset = sketches.into_iter().next();
    }
    out
}

/// Decodes a `SWP104` tube (`UGS::SWEEP_cable_parms`): outer diameter and
/// optional inner diameter expressions, plus Boolean mode.
pub(crate) fn parse_tube_construction(
    payload: &[u8],
    types: &[TypeDefinition<'_>],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<ResolvedTube> {
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return None;
    }
    if class_name(types, *payload.first()?) != Some("UGS::SWEEP_cable_parms") {
        return None;
    }
    let mut named_exps = Vec::new();
    for (_, token) in iter_payload_refs(payload) {
        if let Some(name) = resolve_expression_name(token.value(), ext_links, exp_tables) {
            named_exps.push(name.to_owned());
        }
    }
    if named_exps.len() != 2 {
        return None;
    }
    let mut iter = named_exps.into_iter();
    Some(ResolvedTube {
        outer_diameter_expression: iter.next()?,
        inner_diameter_expression: iter.next(),
        boolean: parse_boolean_component_mode(payload),
    })
}

/// Decodes the constant rolling-ball radius expression of a `BLEND` operation
/// (`<radius_ref> ff 01 01 00 00 00 00 00 <shifted_f64_tol>`).
pub(crate) fn parse_blend_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<ResolvedBlend> {
    let mut candidates = BTreeSet::new();
    let mut scan = 0;
    while scan + BLEND_RADIUS_SUFFIX.len() + 8 <= payload.len() {
        let Some(rel) = find(&payload[scan..], &BLEND_RADIUS_SUFFIX) else {
            break;
        };
        let pos = scan + rel;
        let tol_at = pos + BLEND_RADIUS_SUFFIX.len();
        if payload
            .get(tol_at..tol_at + 8)
            .and_then(ShiftedBinary64::read)
            .is_some()
        {
            let token = (pos >= 3)
                .then(|| PayloadIndexToken::read(&payload[pos - 3..pos]))
                .flatten()
                .filter(|t| t.raw().len() == 3)
                .or_else(|| {
                    (pos >= 2)
                        .then(|| PayloadIndexToken::read(&payload[pos - 2..pos]))
                        .flatten()
                        .filter(|t| t.raw().len() == 2)
                });
            if let Some(tok) = token {
                if let Some(name) = resolve_expression_name(tok.value(), ext_links, exp_tables) {
                    candidates.insert(name.to_owned());
                }
            }
        }
        scan = pos + 1;
    }
    if candidates.len() != 1 {
        return None;
    }
    Some(ResolvedBlend {
        radius_expression: candidates.into_iter().next()?,
    })
}

/// Decodes the symmetric, asymmetric, or offset-and-angle size expressions of
/// a `CHAMFER` operation.
pub(crate) fn parse_chamfer_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<ResolvedChamfer> {
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return None;
    }
    ShiftedBinary64::read(payload.get(5..13)?)?;
    if payload.get(13..15) != Some(&[0x01, 0x02]) {
        return None;
    }
    let edge_collector = PayloadIndexToken::read(payload.get(15..)?)?;
    let mut at = 15 + edge_collector.raw().len();
    if payload.get(at..at + 2) != Some(&[0x01, 0x02]) {
        return None;
    }
    // Skip `01 02 <chain_set_cls>`.
    at += 3;
    let slot0 = read_nullable_payload_ref(payload, &mut at)?;
    let slot1 = read_nullable_payload_ref(payload, &mut at)?;
    let slot2 = read_nullable_payload_ref(payload, &mut at)?;
    let exp = |tok: PayloadIndexToken| {
        resolve_expression_name(tok.value(), ext_links, exp_tables).map(str::to_owned)
    };
    match (slot0, slot1, slot2) {
        (NullablePayloadRef::Ref(t0), NullablePayloadRef::Null, NullablePayloadRef::Null) => {
            Some(ResolvedChamfer::Symmetric(exp(t0)?))
        }
        (NullablePayloadRef::Ref(t0), NullablePayloadRef::Ref(t1), NullablePayloadRef::Null) => {
            Some(ResolvedChamfer::Asymmetric {
                first: exp(t0)?,
                second: exp(t1)?,
            })
        }
        (NullablePayloadRef::Ref(t0), NullablePayloadRef::Null, NullablePayloadRef::Ref(t2)) => {
            Some(ResolvedChamfer::OffsetAndAngle {
                distance: exp(t0)?,
                angle: exp(t2)?,
            })
        }
        _ => None,
    }
}

enum NullablePayloadRef {
    Null,
    Ref(PayloadIndexToken),
}

fn read_nullable_payload_ref(payload: &[u8], at: &mut usize) -> Option<NullablePayloadRef> {
    if payload.get(*at) == Some(&0xff) {
        *at += 1;
        return Some(NullablePayloadRef::Null);
    }
    let tok = PayloadIndexToken::read(payload.get(*at..)?)?;
    *at += tok.raw().len();
    Some(NullablePayloadRef::Ref(tok))
}

/// Decodes the wall-thickness expression of a `SHELL` operation
/// (`<cls> 00 00 01 00 <tol:8> <6 om_scalars> <thick_ref> ff ff`).
pub(crate) fn parse_shell_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<ResolvedShell> {
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return None;
    }
    ShiftedBinary64::read(payload.get(5..13)?)?;
    let mut at = 13;
    for _ in 0..6 {
        read_om_scalar(payload, &mut at)?;
    }
    let thick = PayloadIndexToken::read(payload.get(at..)?)?;
    let after = at + thick.raw().len();
    if payload.get(after..after + 2) != Some(&[0xff, 0xff]) {
        return None;
    }
    let name = resolve_expression_name(thick.value(), ext_links, exp_tables)?;
    Some(ResolvedShell {
        thickness_expression: name.to_owned(),
    })
}

/// Decodes the draft angle expression, pull direction (`UGS::DIRR`), and
/// neutral plane (`DatumPlane`) of a `DRAFT` operation.
pub(crate) fn parse_draft_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    exp_tables: &[ExpressionObjectTable<'_>],
    tolerances: &Tolerances,
) -> ResolvedDraft {
    let mut out = ResolvedDraft::default();
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return out;
    }
    let mut angles = BTreeSet::new();
    let mut pulls = Vec::new();
    let mut planes = Vec::new();
    for (_, token) in iter_payload_refs(payload) {
        if let Some(name) = resolve_expression_name(token.value(), ext_links, exp_tables) {
            angles.insert(name.to_owned());
        }
        let Some(link) = ext_links.get(token.value()) else {
            continue;
        };
        if let Some(dir) = resolve_unique_model(model_tables, link.object_id, |table, idx| {
            let (bytes, _) = table.object(idx)?;
            parse_direction_vector(bytes)
        }) {
            if !pulls.contains(&dir) {
                pulls.push(dir);
            }
        }
        if let Some(plane) = resolve_unique_model(model_tables, link.object_id, |table, idx| {
            parse_datum_plane(table, idx, tolerances)
        }) {
            if !planes.contains(&plane) {
                planes.push(plane);
            }
        }
    }
    if angles.len() == 1 {
        out.angle_expression = angles.into_iter().next();
    }
    if pulls.len() == 1 {
        out.pull = pulls.into_iter().next();
    }
    if planes.len() == 1 {
        out.neutral = planes.into_iter().next();
    }
    out
}

/// Decodes the mirror datum plane of a `Mirror Feature` operation.
pub(crate) fn parse_mirror_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    tolerances: &Tolerances,
) -> Option<ResolvedMirror> {
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return None;
    }
    let mut planes = Vec::new();
    for (_, token) in iter_payload_refs(payload) {
        let Some(link) = ext_links.get(token.value()) else {
            continue;
        };
        if let Some(plane) = resolve_unique_model(model_tables, link.object_id, |table, idx| {
            parse_datum_plane(table, idx, tolerances)
        }) {
            if !planes.contains(&plane) {
                planes.push(plane);
            }
        }
    }
    if planes.len() != 1 {
        return None;
    }
    Some(ResolvedMirror {
        plane: planes.into_iter().next()?,
    })
}

/// Decodes the origin, axis direction, diameter expression, and height
/// expression of a `CYLINDER` primitive from its 8 consecutive expression refs.
pub(crate) fn parse_cylinder_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<ResolvedCylinder> {
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return None;
    }
    // Locate 8 consecutive `f0`/`f1` tokens in the leading construction header:
    // 6 unnamed constant scalars (ox, oy, oz, dx, dy, dz) + 2 named expressions (diameter, height).
    for start in 5..payload.len().min(32) {
        let mut at = start;
        let mut tokens = [None; 8];
        let mut ok = true;
        for slot in &mut tokens {
            let Some(tok) = PayloadIndexToken::read(payload.get(at..).unwrap_or(&[])) else {
                ok = false;
                break;
            };
            *slot = Some(tok);
            at += tok.raw().len();
        }
        if !ok {
            continue;
        }
        let tokens = tokens.map(Option::unwrap);
        let mut scalars = [0.0; 6];
        let mut all_scalars = true;
        for (dst, tok) in scalars.iter_mut().zip(&tokens[..6]) {
            let Some(val) = resolve_constant_scalar(tok.value(), ext_links, exp_tables) else {
                all_scalars = false;
                break;
            };
            *dst = val;
        }
        if !all_scalars {
            continue;
        }
        let (Some(diameter_expression), Some(height_expression)) = (
            resolve_expression_name(tokens[6].value(), ext_links, exp_tables),
            resolve_expression_name(tokens[7].value(), ext_links, exp_tables),
        ) else {
            continue;
        };
        let axis_vec = Vector3::new(scalars[3], scalars[4], scalars[5]);
        if (axis_vec.dot(axis_vec).sqrt() - 1.0).abs() > ORTHONORMAL_TOLERANCE {
            continue;
        }
        let origin = FinitePoint3::new(Point3::new(scalars[0], scalars[1], scalars[2]))?;
        let axis = UnitVector3::normalized(axis_vec)?;
        return Some(ResolvedCylinder {
            origin,
            axis,
            diameter_expression: diameter_expression.to_owned(),
            height_expression: height_expression.to_owned(),
        });
    }
    None
}

#[cfg(test)]
mod tests;
