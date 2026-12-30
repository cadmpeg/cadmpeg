// SPDX-License-Identifier: Apache-2.0
//! Cross-section OM feature-construction decoders.
//!
//! Resolves feature-history payloads through the section's `ExtLinkTable` into
//! `model` objects (`UGS::DIRR`, `UGS::AXIS`, `DatumPlane`, sketch curves) and
//! `expressions` objects (`UGS::EXP_expression` names and constant scalars).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::find;
use cadmpeg_ir::design::construction::{AxisValue, FrameValue, PlaneValue};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::units::Tolerances;

use super::extrude_labels::extrude_labels;
use super::model_objects::{
    parse_axis_object, parse_datum_plane, parse_direction_vector, parse_section_sketch_refs,
    read_om_scalar, resolve_unique_model, section_chain_rows, ChainRow, ChainSource,
    ExpressionObjectTable, ExtLinkTable, ModelObjectTable,
};
use super::reference_index::PayloadIndexToken;
use super::scalar::ShiftedBinary64;
use super::TypeDefinition;

pub(crate) mod holes_patterns;
pub(crate) use holes_patterns::{
    parse_hole_construction, parse_pattern_construction, ResolvedHole, ResolvedHoleShape,
    ResolvedPattern,
};

const STD_FEATURE_HEADER: [u8; 4] = [0x00, 0x00, 0x01, 0x00];
const EXTRUDE_LIMITS_MARKER: [u8; 3] = [0x00, 0x03, 0x00];
const EXTRUDE_DIR_ANCHOR: [u8; 3] = [0xa0, 0x3c, 0x01];
const BOOLEAN_COMPONENT_MARKER: [u8; 5] = [0xe0, 0x7f, 0xff, 0xff, 0xff];
const BOOLEAN_MODE_SUFFIX: [u8; 8] = [0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x01, 0x00];
const BOOLEAN_MODE_SUFFIX_ALT: [u8; 8] = [0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00];
const BLEND_RADIUS_SUFFIX: [u8; 8] = [0xff, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00];
const LEGACY_BLEND_TAIL_PREFIX: [u8; 6] = [0x00, 0xff, 0xff, 0x00, 0x01, 0x02];
const LEGACY_BLEND_TAIL_SUFFIX: [u8; 13] = [
    0xff, 0xff, 0x00, 0x01, 0x01, 0x01, 0x00, 0x00, 0xff, 0x01, 0x03, 0x01, 0x02,
];
const REVOLVE_ANGLES_PREFIX: [u8; 4] = [0x01, 0x00, 0x00, 0x00];
const REVOLVE_ANGLES_PREFIX_NEG: [u8; 4] = [0x81, 0x00, 0x00, 0x00];
const REVOLVE_AXIS_GAP: [u8; 3] = [0xff, 0xff, 0xff];
const SPHERE_HEADER_PREFIX: [u8; 11] = [
    0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00,
];
const MIRROR_MATRIX_MARKER: [u8; 12] = [
    0xff, 0x06, 0xff, 0xff, 0xff, 0xff, 0x01, 0xff, 0x00, 0x00, 0x01, 0x02,
];
const MIRROR_MATRIX_SUFFIX: [u8; 12] = [
    0x00, 0x00, 0x00, 0x01, 0x01, 0x03, 0x02, 0x01, 0x01, 0x00, 0x00, 0xff,
];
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
    Selected,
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
    /// The sketch curves of the profile, by object id and in loop order. Empty
    /// where one of them does not resolve.
    pub(crate) curves: Vec<u32>,
    /// The sketch curve that makes a face, by the label of the face.
    pub(crate) sides: BTreeMap<u32, u32>,
}

impl ResolvedExtrude {
    pub(crate) fn is_empty(&self) -> bool {
        self.sketch_label_offset.is_none()
            && self.direction.is_none()
            && self.limits.is_none()
            && self.boolean.is_none()
            && self.sides.is_empty()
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

/// Cross-section OM operands resolved for a `SPHERE` operation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedSphere {
    pub(crate) center: FinitePoint3,
    pub(crate) diameter_expression: String,
}

/// Cross-section OM operands resolved for a `BLOCK` operation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ResolvedBlock {
    pub(crate) frame: FrameValue,
    pub(crate) size_expressions: [String; 3],
}

/// Cross-section OM offset expressions resolved for a `THICKEN_SHEET` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedThicken {
    pub(crate) first_offset_expression: String,
    pub(crate) second_offset_expression: String,
}

pub(super) fn class_name<'a>(types: &[TypeDefinition<'a>], ordinal: u8) -> Option<&'a str> {
    let idx = usize::from(ordinal).checked_sub(1)?;
    types.get(idx).map(|def| def.name)
}

pub(super) fn resolve_unique_expression<'a, T>(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'a>],
    decode: impl FnMut(&ExpressionObjectTable<'a>, usize) -> Option<T>,
) -> Option<T> {
    let link = ext_links.get(ref_index)?;
    super::model_objects::resolve_unique_oid(
        exp_tables,
        link.object_id,
        ExpressionObjectTable::index_by_oid,
        decode,
    )
}

fn resolve_expression_name<'a>(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'a>],
) -> Option<&'a str> {
    resolve_unique_expression(ref_index, ext_links, exp_tables, |table, idx| {
        table.expression_name(idx)
    })
}

fn resolve_constant_scalar(
    ref_index: u32,
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<f64> {
    resolve_unique_expression(ref_index, ext_links, exp_tables, |table, idx| {
        table.constant_scalar(idx)
    })
}

fn collect_linked_sketches(
    oid: u32,
    model_tables: &[ModelObjectTable<'_>],
    curve_oid_to_sketch: &BTreeMap<u32, u64>,
    sketches: &mut BTreeSet<u64>,
) {
    if let Some(&sketch_offset) = curve_oid_to_sketch.get(&oid) {
        sketches.insert(sketch_offset);
    }
    if let Some(ref_oids) = resolve_unique_model(model_tables, oid, |table, idx| {
        let refs = parse_section_sketch_refs(table, idx);
        (!refs.is_empty()).then_some(refs)
    }) {
        for ref_oid in ref_oids {
            if let Some(&sketch_offset) = curve_oid_to_sketch.get(&ref_oid) {
                sketches.insert(sketch_offset);
            }
        }
    }
}

fn iter_payload_refs(payload: &[u8]) -> Vec<(usize, PayloadIndexToken)> {
    let mut refs = Vec::new();
    let mut at = 0_usize;
    while at < payload.len() {
        let step = if let Some(token) = PayloadIndexToken::read(&payload[at..]) {
            let step = token.raw().len();
            refs.push((at, token));
            step
        } else {
            1
        };
        let Some(next) = at.checked_add(step) else {
            break;
        };
        at = next;
    }
    refs
}

/// Decodes the feature Boolean mode from `UGS::ModlUtils::BooleanComponent`
/// (`e0 7f ff ff ff 01 ... <mode> 01 00 00 01 00 (00|01) 01 00`).
pub(crate) fn parse_boolean_component_mode(payload: &[u8]) -> Option<FeatureBooleanMode> {
    let bp = find(payload, &BOOLEAN_COMPONENT_MARKER)?;
    let after = bp.checked_add(BOOLEAN_COMPONENT_MARKER.len())?;
    if payload.get(after) != Some(&0x01) {
        return None;
    }
    let window_end = after
        .checked_add(48)
        .map_or(payload.len(), |end| payload.len().min(end));
    let window = payload.get(after..window_end)?;
    let has_target = matches!(window.get(1..4), Some([0x01 | 0x00, 0x01, 0x02]));
    let sp =
        find(window, &BOOLEAN_MODE_SUFFIX).or_else(|| find(window, &BOOLEAN_MODE_SUFFIX_ALT))?;
    match *window.get(sp.checked_sub(1)?)? {
        0x01 if !has_target => Some(FeatureBooleanMode::Create),
        0x02 if has_target => Some(FeatureBooleanMode::Unite),
        0x03 if has_target => Some(FeatureBooleanMode::Subtract),
        0x04 if has_target => Some(FeatureBooleanMode::Intersect),
        _ => None,
    }
}

fn find_anchored_extrude_direction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
) -> Option<UnitVector3> {
    const ANCHOR_MIN_LEN: usize = EXTRUDE_DIR_ANCHOR.len() + 2;
    let mut scan = 0_usize;
    while scan
        .checked_add(ANCHOR_MIN_LEN)
        .is_some_and(|end| end <= payload.len())
    {
        let rel = find(&payload[scan..], &EXTRUDE_DIR_ANCHOR)?;
        let pos = scan.checked_add(rel)?;
        let ref_at = pos.checked_add(EXTRUDE_DIR_ANCHOR.len())?;
        if let Some(tok) = PayloadIndexToken::read(payload.get(ref_at..).unwrap_or(&[])) {
            if let Some(link) = ext_links.get(tok.value()) {
                if let Some(dir) =
                    resolve_unique_model(model_tables, link.object_id, |table, idx| {
                        let (bytes, _) = table.object(idx)?;
                        parse_direction_vector(bytes)
                    })
                {
                    return Some(dir);
                }
            }
        }
        scan = pos.checked_add(1)?;
    }
    None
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
    let mut chain_rows = BTreeMap::new();
    for (_, token) in iter_payload_refs(payload) {
        let Some(link) = ext_links.get(token.value()) else {
            continue;
        };
        for row in resolve_unique_model(model_tables, link.object_id, |table, idx| {
            let rows = section_chain_rows(table, idx);
            (!rows.is_empty()).then_some(rows)
        })
        .unwrap_or_default()
        {
            if let Some(curve) = row.curve {
                chain_rows
                    .entry(curve)
                    .and_modify(|known| {
                        if *known != Some(row) {
                            *known = None;
                        }
                    })
                    .or_insert(Some(row));
            }
        }
        collect_linked_sketches(
            link.object_id,
            model_tables,
            curve_oid_to_sketch,
            &mut sketches,
        );
        if let Some(dir) = resolve_unique_model(model_tables, link.object_id, |table, idx| {
            let (bytes, _) = table.object(idx)?;
            parse_direction_vector(bytes)
        }) {
            if !directions.contains(&dir) {
                directions.push(dir);
            }
        }
    }
    out.direction =
        find_anchored_extrude_direction(payload, ext_links, model_tables).or_else(|| {
            (directions.len() == 1)
                .then(|| directions.into_iter().next())
                .flatten()
        });
    if sketches.len() == 1 {
        out.sketch_label_offset = sketches.into_iter().next();
    }
    if let Some(labels) = extrude_labels(payload, types) {
        let row = |curve: u32| *chain_rows.get(&ext_links.get(curve)?.object_id)?;
        let mut sources = BTreeMap::new();
        for curves in &labels.loops {
            for (curve, source) in curves.iter().zip(loop_sources(curves, row)) {
                sources.insert(*curve, source);
            }
        }
        out.curves = labels
            .loops
            .iter()
            .flatten()
            .map(|curve| *sources.get(curve)?)
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        out.sides = labels
            .sides
            .into_iter()
            .filter_map(|(label, curve)| Some((label, (*sources.get(&curve)?)?)))
            .collect();
    }
    out
}

/// The sketch curve of each curve of a loop. A row that states only its
/// neighbours leaves its own curve to the rows of these.
fn loop_sources(curves: &[u32], row: impl Fn(u32) -> Option<ChainRow>) -> Vec<Option<u32>> {
    let rows = curves.iter().map(|curve| row(*curve)).collect::<Vec<_>>();
    let len = rows.len();
    (0..len)
        .map(|at| match rows[at]?.source {
            ChainSource::Curve(source) => source,
            ChainSource::Between { .. } => {
                let prev_at = if at == 0 {
                    len.checked_sub(1)?
                } else {
                    at.checked_sub(1)?
                };
                let next_at = if at.checked_add(1) == Some(len) {
                    0
                } else {
                    at.checked_add(1)?
                };
                let ChainSource::Between { next, .. } = rows.get(prev_at).copied()??.source else {
                    return None;
                };
                let ChainSource::Between { previous, .. } = rows.get(next_at).copied()??.source
                else {
                    return None;
                };
                next.filter(|own| Some(*own) == previous)
            }
        })
        .collect()
}

fn skip_compact_u15(bytes: &[u8], at: usize) -> Option<usize> {
    let b0 = *bytes.get(at)?;
    if b0 < 0x80 {
        at.checked_add(1)
    } else if b0 != 0xff && at.checked_add(1).is_some_and(|next| next < bytes.len()) {
        at.checked_add(2)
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
    if matches!(sub_name, None | Some("UGS::SNAP_TO_distance")) {
        let start = at.checked_add(1)?;
        let end = at.checked_add(5)?;
        if payload.get(start..end) == Some(&[0x01, 0x01, 0x00, side]) {
            let token = PayloadIndexToken::read(payload.get(end..)?)?;
            let after = end.checked_add(token.raw().len())?;
            if payload.get(after) != Some(&0x01) {
                return None;
            }
            let name = resolve_expression_name(token.value(), ext_links, exp_tables)?;
            return Some((
                ResolvedExtrudeLimit::Distance(name.to_owned()),
                after.checked_add(1)?,
            ));
        }
    }
    if sub_name == Some("UGS::SNAP_TO_thru_all")
        && payload.get(at.checked_add(1)?..at.checked_add(6)?)
            == Some(&[0x01, 0x01, 0x00, side, 0xff])
    {
        let next = skip_compact_u15(payload, at.checked_add(6)?)?;
        return Some((ResolvedExtrudeLimit::ThroughAll, next));
    }
    if sub_name == Some("UGS::SNAP_TO_thru_next")
        && payload.get(at.checked_add(1)?..at.checked_add(6)?)
            == Some(&[0x01, 0x0a, 0x00, side, 0xff])
    {
        let next = skip_compact_u15(payload, at.checked_add(6)?)?;
        return Some((ResolvedExtrudeLimit::Next, next));
    }
    if sub_name == Some("UGS::SNAP_TO_selected") {
        let start = at.checked_add(1)?;
        let end6 = at.checked_add(6)?;
        if payload.get(start..end6) == Some(&[0x03, 0x03, 0x00, side, 0x00]) {
            let mut cursor = end6;
            if payload.get(cursor) == Some(&0xff) {
                cursor = cursor.checked_add(1)?;
            } else {
                let token = PayloadIndexToken::read(payload.get(cursor..)?)?;
                resolve_expression_name(token.value(), ext_links, exp_tables)?;
                cursor = cursor.checked_add(token.raw().len())?;
            }
            let next = skip_compact_u15(payload, cursor)?;
            return Some((ResolvedExtrudeLimit::Selected, next));
        }
        let end7 = at.checked_add(7)?;
        if matches!(
            payload.get(start..end7),
            Some([0x01, 0x06, 0x00 | 0x01, 0x00, 0x00, 0xff])
        ) {
            let next = skip_compact_u15(payload, end7)?;
            return Some((ResolvedExtrudeLimit::Selected, next));
        }
    }
    None
}

fn is_extrude_limit_tail(bytes: Option<&[u8]>) -> bool {
    matches!(bytes, Some([0x00, 0x00, 0x01 | 0x02]))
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

    // Symmetric limit: `<start_distance> 00 00 (01|02)`
    if is_extrude_limit_tail(
        after_start
            .checked_add(3)
            .and_then(|end| payload.get(after_start..end)),
    ) {
        if let ResolvedExtrudeLimit::Distance(name) = start {
            if matches!(lim_class, None | Some("UGS::LIMITS_SYMMETRIC")) {
                return Some(ResolvedExtrudeLimits::SymmetricTotal(name));
            }
        }
        return None;
    }

    // Non-symmetric limit: `<start_limit><end_limit> (00 00 (01|02) | <same_lim_cls>)`
    if !matches!(lim_class, None | Some("UGS::LIMITS_NON_SYMMETRIC")) {
        return None;
    }
    let (end, after_end) =
        parse_extrude_limit_item(payload, after_start, 0x00, types, ext_links, exp_tables)?;
    let has_tail = is_extrude_limit_tail(
        after_end
            .checked_add(3)
            .and_then(|end_pos| payload.get(after_end..end_pos)),
    ) || (payload.get(after_end) == payload.get(24)
        && after_end.checked_add(1).is_some_and(|next| {
            parse_extrude_limit_item(payload, next, 0x01, types, ext_links, exp_tables).is_some()
        }));
    has_tail.then_some(ResolvedExtrudeLimits::Between { start, end })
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
    length_scale: f64,
) -> ResolvedRevolve {
    let mut out = ResolvedRevolve::default();
    if payload.get(1..5) != Some(&STD_FEATURE_HEADER) {
        return out;
    }
    out.boolean = parse_boolean_component_mode(payload);

    // Angle + axis frame: `(01|81) 00 00 00 <start_ref> <end_ref> ff ff ff <axis_ref>`
    let mut scan = 0_usize;
    while scan.checked_add(12).is_some_and(|end| end <= payload.len()) {
        let next_pos = find(&payload[scan..], &REVOLVE_ANGLES_PREFIX);
        let next_neg = find(&payload[scan..], &REVOLVE_ANGLES_PREFIX_NEG);
        let Some(rel) = (match (next_pos, next_neg) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }) else {
            break;
        };
        let Some(pos) = scan.checked_add(rel) else {
            break;
        };
        let matched = (|| {
            let start_at = pos.checked_add(4)?;
            let start_tok = PayloadIndexToken::read(payload.get(start_at..)?)?;
            let end_at = start_at.checked_add(start_tok.raw().len())?;
            let end_tok = PayloadIndexToken::read(payload.get(end_at..)?)?;
            let gap_at = end_at.checked_add(end_tok.raw().len())?;
            let gap_end = gap_at.checked_add(3)?;
            if payload.get(gap_at..gap_end) != Some(&REVOLVE_AXIS_GAP) {
                return None;
            }
            let axis_tok = PayloadIndexToken::read(payload.get(gap_end..)?)?;
            let axis = ext_links.get(axis_tok.value()).and_then(|link| {
                resolve_unique_model(model_tables, link.object_id, |table, idx| {
                    let (bytes, _) = table.object(idx)?;
                    parse_axis_object(bytes, length_scale)
                })
            });
            let start_exp = resolve_expression_name(start_tok.value(), ext_links, exp_tables);
            let end_exp = resolve_expression_name(end_tok.value(), ext_links, exp_tables);
            (axis.is_some() || (start_exp.is_some() && end_exp.is_some())).then(|| {
                (
                    axis,
                    start_exp.map(str::to_owned),
                    end_exp.map(str::to_owned),
                )
            })
        })();
        if let Some((axis, start_angle_expression, end_angle_expression)) = matched {
            out.axis = axis;
            out.start_angle_expression = start_angle_expression;
            out.end_angle_expression = end_angle_expression;
            break;
        }
        let Some(next) = pos.checked_add(1) else {
            break;
        };
        scan = next;
    }

    let mut sketches = BTreeSet::new();
    for (_, token) in iter_payload_refs(payload) {
        if let Some(link) = ext_links.get(token.value()) {
            collect_linked_sketches(
                link.object_id,
                model_tables,
                curve_oid_to_sketch,
                &mut sketches,
            );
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
    const BLEND_MIN_LEN: usize = BLEND_RADIUS_SUFFIX.len() + 8;
    let mut candidates = BTreeSet::new();
    let mut scan = 0_usize;
    while scan
        .checked_add(BLEND_MIN_LEN)
        .is_some_and(|end| end <= payload.len())
    {
        let Some(rel) = find(&payload[scan..], &BLEND_RADIUS_SUFFIX) else {
            break;
        };
        let Some(pos) = scan.checked_add(rel) else {
            break;
        };
        let Some(tol_at) = pos.checked_add(BLEND_RADIUS_SUFFIX.len()) else {
            break;
        };
        let Some(tol_end) = tol_at.checked_add(8) else {
            break;
        };
        if payload
            .get(tol_at..tol_end)
            .and_then(ShiftedBinary64::read)
            .is_some()
        {
            let token = pos
                .checked_sub(3)
                .and_then(|start| payload.get(start..pos))
                .and_then(PayloadIndexToken::read)
                .filter(|t| t.raw().len() == 3)
                .or_else(|| {
                    pos.checked_sub(2)
                        .and_then(|start| payload.get(start..pos))
                        .and_then(PayloadIndexToken::read)
                        .filter(|t| t.raw().len() == 2)
                });
            if let Some(tok) = token {
                if let Some(name) = resolve_expression_name(tok.value(), ext_links, exp_tables) {
                    candidates.insert(name.to_owned());
                }
            }
        }
        let Some(next) = pos.checked_add(1) else {
            break;
        };
        scan = next;
    }
    if candidates.len() == 1 {
        return Some(ResolvedBlend {
            radius_expression: candidates.into_iter().next()?,
        });
    }
    if !candidates.is_empty() {
        return None;
    }
    // Legacy edge-blend constant-radius frame:
    // `00 00 01 02 <collector_ref> 01 02 <rad_ref> 00 ff ff 00 01 02 <cls> ff ff 00 01 01 01 00 00 ff 01 03 01 02`
    let mut legacy = BTreeSet::new();
    let mut lscan = 0_usize;
    while lscan
        .checked_add(28)
        .is_some_and(|end| end <= payload.len())
    {
        let Some(rel) = find(&payload[lscan..], &[0x00, 0x00, 0x01, 0x02]) else {
            break;
        };
        let Some(pos) = lscan.checked_add(rel) else {
            break;
        };
        let matched = (|| {
            let ref1_at = pos.checked_add(4)?;
            let tok1 = PayloadIndexToken::read(payload.get(ref1_at..)?)?;
            let mid = ref1_at.checked_add(tok1.raw().len())?;
            let mid_end = mid.checked_add(2)?;
            if payload.get(mid..mid_end) != Some(&[0x01, 0x02]) {
                return None;
            }
            let tok2 = PayloadIndexToken::read(payload.get(mid_end..)?)?;
            let tail = mid_end.checked_add(tok2.raw().len())?;
            let tail_prefix_end = tail.checked_add(LEGACY_BLEND_TAIL_PREFIX.len())?;
            let tail_suffix_start = tail_prefix_end.checked_add(1)?;
            let tail_suffix_end = tail_suffix_start.checked_add(LEGACY_BLEND_TAIL_SUFFIX.len())?;
            if payload.get(tail..tail_prefix_end) != Some(&LEGACY_BLEND_TAIL_PREFIX)
                || payload.get(tail_suffix_start..tail_suffix_end)
                    != Some(&LEGACY_BLEND_TAIL_SUFFIX)
            {
                return None;
            }
            resolve_expression_name(tok2.value(), ext_links, exp_tables).map(str::to_owned)
        })();
        if let Some(name) = matched {
            legacy.insert(name);
        }
        let Some(next) = pos.checked_add(1) else {
            break;
        };
        lscan = next;
    }
    if legacy.len() != 1 {
        return None;
    }
    Some(ResolvedBlend {
        radius_expression: legacy.into_iter().next()?,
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
    if payload.get(13..15) == Some(&[0x01, 0x02]) {
        let edge_collector = PayloadIndexToken::read(payload.get(15..)?)?;
        let mut at = 15_usize.checked_add(edge_collector.raw().len())?;
        if payload.get(at..at.checked_add(2)?) != Some(&[0x01, 0x02]) {
            return None;
        }
        // Skip `01 02 <chain_set_cls>`.
        at = at.checked_add(3)?;
        let slot0 = read_nullable_payload_ref(payload, &mut at)?;
        let slot1 = read_nullable_payload_ref(payload, &mut at)?;
        let slot2 = read_nullable_payload_ref(payload, &mut at)?;
        let exp = |tok: PayloadIndexToken| {
            resolve_expression_name(tok.value(), ext_links, exp_tables).map(str::to_owned)
        };
        return match (slot0, slot1, slot2) {
            (NullablePayloadRef::Ref(t0), NullablePayloadRef::Null, NullablePayloadRef::Null) => {
                Some(ResolvedChamfer::Symmetric(exp(t0)?))
            }
            (
                NullablePayloadRef::Ref(t0),
                NullablePayloadRef::Ref(t1),
                NullablePayloadRef::Null,
            ) => Some(ResolvedChamfer::Asymmetric {
                first: exp(t0)?,
                second: exp(t1)?,
            }),
            (
                NullablePayloadRef::Ref(t0),
                NullablePayloadRef::Null,
                NullablePayloadRef::Ref(t2),
            ) => Some(ResolvedChamfer::OffsetAndAngle {
                distance: exp(t0)?,
                angle: exp(t2)?,
            }),
            _ => None,
        };
    }

    // Legacy chamfer layout: `<cls> 00 00 01 00 <tol:8> <15 om_scalars> <d1> <d2> <angle> ff`.
    let mut at = 13_usize;
    for _ in 0..15 {
        read_om_scalar(payload, &mut at)?;
    }
    let t0 = PayloadIndexToken::read(payload.get(at..)?)?;
    at = at.checked_add(t0.raw().len())?;
    let t1 = PayloadIndexToken::read(payload.get(at..)?)?;
    at = at.checked_add(t1.raw().len())?;
    let t2 = PayloadIndexToken::read(payload.get(at..)?)?;
    at = at.checked_add(t2.raw().len())?;
    if payload.get(at) != Some(&0xff) {
        return None;
    }
    let first = resolve_expression_name(t0.value(), ext_links, exp_tables)?.to_owned();
    if let Some(second) = resolve_expression_name(t1.value(), ext_links, exp_tables) {
        return Some(ResolvedChamfer::Asymmetric {
            first,
            second: second.to_owned(),
        });
    }
    if let Some(angle) = resolve_expression_name(t2.value(), ext_links, exp_tables) {
        return Some(ResolvedChamfer::OffsetAndAngle {
            distance: first,
            angle: angle.to_owned(),
        });
    }
    // Symmetric legacy chamfer stores constant scalar fallback for d2 and 45 deg angle.
    let d2_const = resolve_constant_scalar(t1.value(), ext_links, exp_tables)?;
    let ang_const = resolve_constant_scalar(t2.value(), ext_links, exp_tables)?;
    (d2_const > 0.0 && (ang_const - 45.0).abs() <= 1.0e-3)
        .then_some(ResolvedChamfer::Symmetric(first))
}

pub(super) enum NullablePayloadRef {
    Null,
    Ref(PayloadIndexToken),
}

pub(super) fn read_nullable_payload_ref(
    payload: &[u8],
    at: &mut usize,
) -> Option<NullablePayloadRef> {
    if payload.get(*at) == Some(&0xff) {
        *at = at.checked_add(1)?;
        return Some(NullablePayloadRef::Null);
    }
    let tok = PayloadIndexToken::read(payload.get(*at..)?)?;
    *at = at.checked_add(tok.raw().len())?;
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
    let mut at = 13_usize;
    for _ in 0..6 {
        read_om_scalar(payload, &mut at)?;
    }
    let thick = PayloadIndexToken::read(payload.get(at..)?)?;
    let after = at.checked_add(thick.raw().len())?;
    if payload.get(after..after.checked_add(2)?) != Some(&[0xff, 0xff]) {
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
    length_scale: f64,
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
            parse_datum_plane(table, idx, length_scale, tolerances)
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

/// Decodes the mirror plane of a `Mirror Feature` operation from a unique
/// linked `DatumPlane` object or from its inline 3x4 Householder reflection
/// matrix `[M | t]`.
pub(crate) fn parse_mirror_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    model_tables: &[ModelObjectTable<'_>],
    length_scale: f64,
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
            parse_datum_plane(table, idx, length_scale, tolerances)
        }) {
            if !planes.contains(&plane) {
                planes.push(plane);
            }
        }
    }
    if planes.len() == 1 {
        return Some(ResolvedMirror {
            plane: planes.into_iter().next()?,
        });
    }
    parse_inline_mirror_plane(payload, length_scale, tolerances)
        .map(|plane| ResolvedMirror { plane })
}

fn parse_inline_mirror_plane(
    payload: &[u8],
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<PlaneValue> {
    let mp = find(payload, &MIRROR_MATRIX_MARKER)?;
    // Skip `MIRROR_MATRIX_MARKER` plus the 1-byte matrix class ordinal.
    let mut at = mp.checked_add(MIRROR_MATRIX_MARKER.len())?.checked_add(1)?;
    let mut vals = [0.0; 12];
    for dst in &mut vals {
        *dst = read_om_scalar(payload, &mut at)?;
    }
    if payload.get(at..at.checked_add(MIRROR_MATRIX_SUFFIX.len())?) != Some(&MIRROR_MATRIX_SUFFIX) {
        return None;
    }
    let m = [
        [vals[0], vals[1], vals[2]],
        [vals[4], vals[5], vals[6]],
        [vals[8], vals[9], vals[10]],
    ];
    let t = Vector3::new(vals[3], vals[7], vals[11]);

    // Extract unit normal from the largest-norm row of `M - I` and verify
    // `M == I - 2 n n^T` with `det(M) == -1`.
    let mut best_row = Vector3::new(0.0, 0.0, 0.0);
    let mut best_len_sq = 0.0;
    for (r, row) in m.iter().enumerate() {
        let candidate = Vector3::new(
            row[0] - if r == 0 { 1.0 } else { 0.0 },
            row[1] - if r == 1 { 1.0 } else { 0.0 },
            row[2] - if r == 2 { 1.0 } else { 0.0 },
        );
        let len_sq = candidate.dot(candidate);
        if len_sq > best_len_sq {
            best_len_sq = len_sq;
            best_row = candidate;
        }
    }
    if best_len_sq <= ORTHONORMAL_TOLERANCE * ORTHONORMAL_TOLERANCE {
        return None;
    }
    let normal = UnitVector3::normalized(best_row)?;
    let n = Vector3::from(normal);
    let n_arr = [n.x, n.y, n.z];
    for (r, row) in m.iter().enumerate() {
        for (c, &entry) in row.iter().enumerate() {
            let expected = (if r == c { 1.0 } else { 0.0 }) - 2.0 * n_arr[r] * n_arr[c];
            if (entry - expected).abs() > ORTHONORMAL_TOLERANCE {
                return None;
            }
        }
    }
    let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
        - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
        + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    if (det + 1.0).abs() > ORTHONORMAL_TOLERANCE {
        return None;
    }

    // For a reflection across a plane passing through `p0`, `t = 2 (n · p0) n`.
    let t_proj = t.dot(n);
    let t_perp = Vector3::new(t.x - t_proj * n.x, t.y - t_proj * n.y, t.z - t_proj * n.z);
    let t_norm = t.dot(t).sqrt();
    if t_perp.dot(t_perp).sqrt() > ORTHONORMAL_TOLERANCE * (1.0 + t_norm) {
        return None;
    }
    let half_dist = 0.5 * t_proj * length_scale;
    let origin = FinitePoint3::new(Point3::new(
        half_dist * n.x,
        half_dist * n.y,
        half_dist * n.z,
    ))?;
    let reference = if n.x.abs() < 0.9 {
        Vector3::new(1.0, 0.0, 0.0)
    } else {
        Vector3::new(0.0, 1.0, 0.0)
    };
    let x_axis = normal.perpendicular_direction(reference)?;
    let plane = PlaneValue {
        origin,
        normal,
        x_axis,
    };
    plane.is_orthonormal(tolerances).then_some(plane)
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
            let Some(next) = at.checked_add(tok.raw().len()) else {
                ok = false;
                break;
            };
            at = next;
        }
        if !ok {
            continue;
        }
        let [Some(t0), Some(t1), Some(t2), Some(t3), Some(t4), Some(t5), Some(t6), Some(t7)] =
            tokens
        else {
            continue;
        };
        let tokens = [t0, t1, t2, t3, t4, t5, t6, t7];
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

/// Decodes the center (in mm) and diameter expression of a `SPHERE` primitive
/// (`<cls> 00 00 01 00 01 00 00 01 01 00 00 <cx> <cy> <cz> <dia_exp> ff`).
pub(crate) fn parse_sphere_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
    length_scale: f64,
) -> Option<ResolvedSphere> {
    if payload.get(1..12) != Some(&SPHERE_HEADER_PREFIX) {
        return None;
    }
    let mut at = 12_usize;
    let mut coords = [0.0; 3];
    for dst in &mut coords {
        let tok = PayloadIndexToken::read(payload.get(at..)?)?;
        at = at.checked_add(tok.raw().len())?;
        *dst = resolve_constant_scalar(tok.value(), ext_links, exp_tables)?;
    }
    let dia_tok = PayloadIndexToken::read(payload.get(at..)?)?;
    at = at.checked_add(dia_tok.raw().len())?;
    if payload.get(at) != Some(&0xff) {
        return None;
    }
    let diameter_expression =
        resolve_expression_name(dia_tok.value(), ext_links, exp_tables)?.to_owned();
    let center = FinitePoint3::new(Point3::new(
        coords[0] * length_scale,
        coords[1] * length_scale,
        coords[2] * length_scale,
    ))?;
    Some(ResolvedSphere {
        center,
        diameter_expression,
    })
}

/// Decodes the 18-expression `BLOCK` primitive layout
/// (`<cls> 00 00 01 00 00 <origin:3 const> <size:3 named> <corners:6 const> <x_axis:3 const> <y_axis:3 const>`).
pub(crate) fn parse_block_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
    length_scale: f64,
    tolerances: &Tolerances,
) -> Option<ResolvedBlock> {
    if payload.get(1..6) != Some(&[0x00, 0x00, 0x01, 0x00, 0x00]) {
        return None;
    }
    let mut at = 6_usize;
    let read_const = |cur: &mut usize| -> Option<f64> {
        let tok = PayloadIndexToken::read(payload.get(*cur..)?)?;
        *cur = cur.checked_add(tok.raw().len())?;
        resolve_constant_scalar(tok.value(), ext_links, exp_tables)
    };
    let origin = [
        read_const(&mut at)?,
        read_const(&mut at)?,
        read_const(&mut at)?,
    ];
    let size_tokens = super::read_fixed_array::<_, 3>(payload, &mut at, |bytes, offset| {
        let tok = PayloadIndexToken::read(bytes.get(offset..)?)?;
        Some((tok, tok.raw().len()))
    })?;
    let mut size_exps = Vec::with_capacity(3);
    for tok in size_tokens {
        size_exps.push(resolve_expression_name(tok.value(), ext_links, exp_tables)?.to_owned());
    }
    for _ in 0..6 {
        read_const(&mut at)?;
    }
    let u = Vector3::new(
        read_const(&mut at)?,
        read_const(&mut at)?,
        read_const(&mut at)?,
    );
    let v = Vector3::new(
        read_const(&mut at)?,
        read_const(&mut at)?,
        read_const(&mut at)?,
    );
    let w = u.cross(v);
    if (u.dot(u).sqrt() - 1.0).abs() > ORTHONORMAL_TOLERANCE
        || (v.dot(v).sqrt() - 1.0).abs() > ORTHONORMAL_TOLERANCE
        || u.dot(v).abs() > ORTHONORMAL_TOLERANCE
    {
        return None;
    }
    let frame = FrameValue {
        origin: FinitePoint3::new(Point3::new(
            origin[0] * length_scale,
            origin[1] * length_scale,
            origin[2] * length_scale,
        ))?,
        x_axis: UnitVector3::normalized(u)?,
        y_axis: UnitVector3::normalized(v)?,
        z_axis: UnitVector3::normalized(w)?,
    };
    if !frame.is_orthonormal(tolerances) {
        return None;
    }
    let size_expressions: [String; 3] = size_exps.try_into().ok()?;
    Some(ResolvedBlock {
        frame,
        size_expressions,
    })
}

/// Decodes the first and second offset expressions of a `THICKEN_SHEET`
/// operation (`... 00 00 01 00 <om_scalar> <first_ref> <second_ref>`).
pub(crate) fn parse_thicken_construction(
    payload: &[u8],
    ext_links: &ExtLinkTable,
    exp_tables: &[ExpressionObjectTable<'_>],
) -> Option<ResolvedThicken> {
    let hdr = find(payload.get(..payload.len().min(32))?, &STD_FEATURE_HEADER)?;
    let mut at = hdr.checked_add(STD_FEATURE_HEADER.len())?;
    read_om_scalar(payload, &mut at)?;
    let t1 = PayloadIndexToken::read(payload.get(at..)?)?;
    at = at.checked_add(t1.raw().len())?;
    let t2 = PayloadIndexToken::read(payload.get(at..)?)?;
    let first_offset_expression =
        resolve_expression_name(t1.value(), ext_links, exp_tables)?.to_owned();
    let second_offset_expression =
        resolve_expression_name(t2.value(), ext_links, exp_tables)?.to_owned();
    Some(ResolvedThicken {
        first_offset_expression,
        second_offset_expression,
    })
}

#[cfg(test)]
mod tests;
