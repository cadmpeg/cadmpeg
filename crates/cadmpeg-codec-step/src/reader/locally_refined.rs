// SPDX-License-Identifier: Apache-2.0
//! STEP reader for AP242 locally refined splines (`LOCAL_B_SPLINE`,
//! `LOCALLY_REFINED_SPLINE_{CURVE,SURFACE,VOLUME}`, and their
//! `RATIONAL_LOCALLY_REFINED_SPLINE_*` subtypes).
//!
//! Invalid entities and invalid basis/scale/weight/knot entries are isolated
//! with their STEP entity id and exact field/item position while valid
//! siblings continue to decode intact.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, SurfaceId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::unknown::part::Cause;

use crate::ids::{self, kind};
use crate::locally_refined::{
    LinearlyIndependentKind, LocalBSplineBasis, LocallyRefinedAxis, LocallyRefinedKind,
    LocallyRefinedSplineType, StepLocallyRefinedSplineRecord,
};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::claims::Claims;
use super::{RecordExt, ValueExt};

fn decode_str(exchange: &Exchange, value: &Value) -> Option<String> {
    match value {
        Value::String(bytes) => exchange.decode_string(bytes).ok(),
        _ => None,
    }
}

pub(super) struct LocallyRefinedDecodeOutput {
    pub(super) records: Vec<StepLocallyRefinedSplineRecord>,
    pub(super) invalid_curves: BTreeMap<u64, (Cause, LossNote)>,
    pub(super) invalid_surfaces: BTreeMap<u64, (Cause, LossNote)>,
}

fn logical_flag(value: &Value) -> Result<Option<bool>, ()> {
    match value {
        Value::Enumeration(name) => match name.to_ascii_uppercase().as_str() {
            "T" | "TRUE" => Ok(Some(true)),
            "F" | "FALSE" => Ok(Some(false)),
            "U" | "UNKNOWN" => Ok(None),
            _ => Err(()),
        },
        _ => Err(()),
    }
}

fn int_list(value: &Value) -> Option<Vec<i64>> {
    value
        .list()?
        .iter()
        .map(Value::integer)
        .collect::<Option<Vec<_>>>()
}

fn real_list(value: &Value) -> Option<Vec<f64>> {
    value
        .list()?
        .iter()
        .map(Value::number)
        .collect::<Option<Vec<_>>>()
}

fn ref_list(value: &Value) -> Option<Vec<u64>> {
    value
        .list()?
        .iter()
        .map(Value::reference)
        .collect::<Option<Vec<_>>>()
}

fn domain_pair(value: &Value) -> Option<[f64; 2]> {
    let list = value.list()?;
    if list.len() != 2 {
        return None;
    }
    Some([list[0].number()?, list[1].number()?])
}

fn record_name(record: &RawRecord, exchange: &Exchange, simple_offset: usize) -> String {
    if simple_offset == 1 {
        return record
            .partials
            .first()
            .parameters
            .first()
            .and_then(|v| decode_str(exchange, v))
            .unwrap_or_default();
    }
    record
        .partial("REPRESENTATION_ITEM")
        .and_then(|p| p.parameters.first())
        .and_then(|v| decode_str(exchange, v))
        .unwrap_or_default()
}

fn parse_local_b_spline(
    id: u64,
    record: &RawRecord,
    exchange: &Exchange,
) -> Result<LocalBSplineBasis, String> {
    let (base, offset) = if record.partials.len() > 1 {
        (
            record
                .partial("LOCAL_B_SPLINE")
                .ok_or_else(|| format!("LOCAL_B_SPLINE #{id} missing partial"))?,
            0,
        )
    } else {
        (
            record
                .partial("LOCAL_B_SPLINE")
                .ok_or_else(|| format!("LOCAL_B_SPLINE #{id} missing partial"))?,
            1,
        )
    };
    let name = if offset == 1 {
        base.parameters
            .first()
            .and_then(|v| decode_str(exchange, v))
            .unwrap_or_default()
    } else {
        record
            .partial("REPRESENTATION_ITEM")
            .and_then(|p| p.parameters.first())
            .and_then(|v| decode_str(exchange, v))
            .unwrap_or_default()
    };
    let degree = base
        .parameters
        .get(offset)
        .and_then(Value::integer)
        .ok_or_else(|| format!("LOCAL_B_SPLINE #{id} missing integer degree"))?;
    let knots = offset
        .checked_add(1)
        .and_then(|idx| base.parameters.get(idx))
        .and_then(int_list)
        .ok_or_else(|| format!("LOCAL_B_SPLINE #{id} missing integer knots list"))?;
    let multiplicities = offset
        .checked_add(2)
        .and_then(|idx| base.parameters.get(idx))
        .and_then(int_list)
        .ok_or_else(|| format!("LOCAL_B_SPLINE #{id} missing integer multiplicities list"))?;
    Ok(LocalBSplineBasis {
        name,
        degree,
        knots,
        multiplicities,
    })
}

fn resolve_bases(
    axis_label: &str,
    refs: &[u64],
    bases: &BTreeMap<u64, LocalBSplineBasis>,
    base_errors: &BTreeMap<u64, String>,
) -> Result<Vec<LocalBSplineBasis>, String> {
    let mut out = Vec::with_capacity(refs.len());
    for (idx, &basis_id) in refs.iter().enumerate() {
        if let Some(basis) = bases.get(&basis_id) {
            out.push(basis.clone());
        } else if let Some(err) = base_errors.get(&basis_id) {
            return Err(format!(
                "{axis_label}_b_splines[{idx}] (#{basis_id}): {err}"
            ));
        } else {
            return Err(format!(
                "{axis_label}_b_splines[{idx}] references missing LOCAL_B_SPLINE #{basis_id}"
            ));
        }
    }
    Ok(out)
}

fn resolve_points(
    refs: &[u64],
    points: &BTreeMap<u64, FinitePoint3>,
) -> Result<Vec<[f64; 3]>, String> {
    let mut out = Vec::with_capacity(refs.len());
    for (idx, &pt_id) in refs.iter().enumerate() {
        let Some(point) = points.get(&pt_id).copied() else {
            return Err(format!(
                "control_points_list[{idx}] references missing CARTESIAN_POINT #{pt_id}"
            ));
        };
        let p = point.get();
        out.push([p.x, p.y, p.z]);
    }
    Ok(out)
}

fn parse_spline_record(
    id: u64,
    record: &RawRecord,
    kind: LocallyRefinedKind,
    exchange: &Exchange,
    bases: &BTreeMap<u64, LocalBSplineBasis>,
    base_errors: &BTreeMap<u64, String>,
    points: &BTreeMap<u64, FinitePoint3>,
) -> Result<(StepLocallyRefinedSplineRecord, BTreeSet<u64>), String> {
    let entity_name = kind.entity_name();
    let rational_name = kind.rational_entity_name();
    let (base, offset) = if record.partials.len() > 1 {
        (
            record
                .partial(entity_name)
                .ok_or_else(|| format!("{entity_name} #{id} missing partial"))?,
            0,
        )
    } else {
        (
            record
                .partial(entity_name)
                .ok_or_else(|| format!("{entity_name} #{id} missing partial"))?,
            1,
        )
    };
    let name = record_name(record, exchange, offset);
    let mut referenced_bases = BTreeSet::new();

    let (axes, cp_refs, scaling_factors, linearly_independent, spline_type, self_intersect) =
        match kind {
            LocallyRefinedKind::Curve => {
                let b_refs = base
                    .parameters
                    .get(offset)
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "b_splines: missing list of LOCAL_B_SPLINE references".to_owned()
                    })?;
                referenced_bases.extend(b_refs.iter().copied());
                let b_splines = resolve_bases("u", &b_refs, bases, base_errors)?;
                let knot_values = offset
                    .checked_add(1)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| "knot_values: missing list of real knot values".to_owned())?;
                let cp_refs = offset
                    .checked_add(2)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "control_points_list: missing list of CARTESIAN_POINT references".to_owned()
                    })?;
                let scaling_factors = offset
                    .checked_add(3)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| {
                        "scaling_factors: missing list of real scaling factors".to_owned()
                    })?;
                let closed = offset
                    .checked_add(4)
                    .and_then(|idx| base.parameters.get(idx))
                    .ok_or_else(|| "closed_curve: missing logical flag".to_owned())
                    .and_then(|v| {
                        logical_flag(v)
                            .map_err(|()| "closed_curve: invalid logical flag".to_owned())
                    })?;
                let spline_type = offset
                    .checked_add(5)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(Value::enumeration)
                    .and_then(LocallyRefinedSplineType::from_token)
                    .ok_or_else(|| {
                        "locally_refined_spline_type: invalid or missing enum".to_owned()
                    })?;
                let self_intersect = offset
                    .checked_add(6)
                    .and_then(|idx| base.parameters.get(idx))
                    .ok_or_else(|| "self_intersect: missing logical flag".to_owned())
                    .and_then(|v| {
                        logical_flag(v)
                            .map_err(|()| "self_intersect: invalid logical flag".to_owned())
                    })?;
                let domain = offset
                    .checked_add(7)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(domain_pair)
                    .ok_or_else(|| "domain: expected [min, max] real pair".to_owned())?;
                (
                    vec![LocallyRefinedAxis {
                        knot_values,
                        b_splines,
                        domain,
                        closed,
                    }],
                    cp_refs,
                    scaling_factors,
                    None,
                    spline_type,
                    self_intersect,
                )
            }
            LocallyRefinedKind::Surface => {
                let u_refs = base
                    .parameters
                    .get(offset)
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "u_b_splines: missing list of LOCAL_B_SPLINE references".to_owned()
                    })?;
                let v_refs = offset
                    .checked_add(1)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "v_b_splines: missing list of LOCAL_B_SPLINE references".to_owned()
                    })?;
                referenced_bases.extend(u_refs.iter().copied());
                referenced_bases.extend(v_refs.iter().copied());
                let u_b_splines = resolve_bases("u", &u_refs, bases, base_errors)?;
                let v_b_splines = resolve_bases("v", &v_refs, bases, base_errors)?;
                let u_knots = offset
                    .checked_add(2)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| "u_knots: missing list of real knot values".to_owned())?;
                let v_knots = offset
                    .checked_add(3)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| "v_knots: missing list of real knot values".to_owned())?;
                let cp_refs = offset
                    .checked_add(4)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "control_points_list: missing list of CARTESIAN_POINT references".to_owned()
                    })?;
                let scaling_factors = offset
                    .checked_add(5)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| {
                        "scaling_factors: missing list of real scaling factors".to_owned()
                    })?;
                let linearly_independent = offset
                    .checked_add(6)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(Value::enumeration)
                    .and_then(LinearlyIndependentKind::from_token)
                    .ok_or_else(|| "linearly_independent: invalid or missing enum".to_owned())?;
                let spline_type = offset
                    .checked_add(7)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(Value::enumeration)
                    .and_then(LocallyRefinedSplineType::from_token)
                    .ok_or_else(|| {
                        "locally_refined_spline_type: invalid or missing enum".to_owned()
                    })?;
                let self_intersect = offset
                    .checked_add(8)
                    .and_then(|idx| base.parameters.get(idx))
                    .ok_or_else(|| "self_intersect: missing logical flag".to_owned())
                    .and_then(|v| {
                        logical_flag(v)
                            .map_err(|()| "self_intersect: invalid logical flag".to_owned())
                    })?;
                let u_closed = offset
                    .checked_add(9)
                    .and_then(|idx| base.parameters.get(idx))
                    .ok_or_else(|| "u_closed: missing logical flag".to_owned())
                    .and_then(|v| {
                        logical_flag(v).map_err(|()| "u_closed: invalid logical flag".to_owned())
                    })?;
                let v_closed = offset
                    .checked_add(10)
                    .and_then(|idx| base.parameters.get(idx))
                    .ok_or_else(|| "v_closed: missing logical flag".to_owned())
                    .and_then(|v| {
                        logical_flag(v).map_err(|()| "v_closed: invalid logical flag".to_owned())
                    })?;
                let domain_list = offset
                    .checked_add(11)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(Value::list)
                    .filter(|list| list.len() == 2)
                    .ok_or_else(|| "domain: expected 2x2 real list".to_owned())?;
                let u_domain = domain_pair(&domain_list[0])
                    .ok_or_else(|| "domain[0]: expected [min, max] real pair".to_owned())?;
                let v_domain = domain_pair(&domain_list[1])
                    .ok_or_else(|| "domain[1]: expected [min, max] real pair".to_owned())?;
                (
                    vec![
                        LocallyRefinedAxis {
                            knot_values: u_knots,
                            b_splines: u_b_splines,
                            domain: u_domain,
                            closed: u_closed,
                        },
                        LocallyRefinedAxis {
                            knot_values: v_knots,
                            b_splines: v_b_splines,
                            domain: v_domain,
                            closed: v_closed,
                        },
                    ],
                    cp_refs,
                    scaling_factors,
                    Some(linearly_independent),
                    spline_type,
                    self_intersect,
                )
            }
            LocallyRefinedKind::Volume => {
                let u_refs = base
                    .parameters
                    .get(offset)
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "u_b_splines: missing list of LOCAL_B_SPLINE references".to_owned()
                    })?;
                let v_refs = offset
                    .checked_add(1)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "v_b_splines: missing list of LOCAL_B_SPLINE references".to_owned()
                    })?;
                let w_refs = offset
                    .checked_add(2)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "w_b_splines: missing list of LOCAL_B_SPLINE references".to_owned()
                    })?;
                referenced_bases.extend(u_refs.iter().copied());
                referenced_bases.extend(v_refs.iter().copied());
                referenced_bases.extend(w_refs.iter().copied());
                let u_b_splines = resolve_bases("u", &u_refs, bases, base_errors)?;
                let v_b_splines = resolve_bases("v", &v_refs, bases, base_errors)?;
                let w_b_splines = resolve_bases("w", &w_refs, bases, base_errors)?;
                let u_knots = offset
                    .checked_add(3)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| "u_knots: missing list of real knot values".to_owned())?;
                let v_knots = offset
                    .checked_add(4)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| "v_knots: missing list of real knot values".to_owned())?;
                let w_knots = offset
                    .checked_add(5)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| "w_knots: missing list of real knot values".to_owned())?;
                let cp_refs = offset
                    .checked_add(6)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(ref_list)
                    .ok_or_else(|| {
                        "control_points_list: missing list of CARTESIAN_POINT references".to_owned()
                    })?;
                let scaling_factors = offset
                    .checked_add(7)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(real_list)
                    .ok_or_else(|| {
                        "scaling_factors: missing list of real scaling factors".to_owned()
                    })?;
                let linearly_independent = offset
                    .checked_add(8)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(Value::enumeration)
                    .and_then(LinearlyIndependentKind::from_token)
                    .ok_or_else(|| "linearly_independent: invalid or missing enum".to_owned())?;
                let spline_type = offset
                    .checked_add(9)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(Value::enumeration)
                    .and_then(LocallyRefinedSplineType::from_token)
                    .ok_or_else(|| {
                        "locally_refined_spline_type: invalid or missing enum".to_owned()
                    })?;
                let domain_list = offset
                    .checked_add(10)
                    .and_then(|idx| base.parameters.get(idx))
                    .and_then(Value::list)
                    .filter(|list| list.len() == 3)
                    .ok_or_else(|| "domain: expected 3x2 real list".to_owned())?;
                let u_domain = domain_pair(&domain_list[0])
                    .ok_or_else(|| "domain[0]: expected [min, max] real pair".to_owned())?;
                let v_domain = domain_pair(&domain_list[1])
                    .ok_or_else(|| "domain[1]: expected [min, max] real pair".to_owned())?;
                let w_domain = domain_pair(&domain_list[2])
                    .ok_or_else(|| "domain[2]: expected [min, max] real pair".to_owned())?;
                (
                    vec![
                        LocallyRefinedAxis {
                            knot_values: u_knots,
                            b_splines: u_b_splines,
                            domain: u_domain,
                            closed: None,
                        },
                        LocallyRefinedAxis {
                            knot_values: v_knots,
                            b_splines: v_b_splines,
                            domain: v_domain,
                            closed: None,
                        },
                        LocallyRefinedAxis {
                            knot_values: w_knots,
                            b_splines: w_b_splines,
                            domain: w_domain,
                            closed: None,
                        },
                    ],
                    cp_refs,
                    scaling_factors,
                    Some(linearly_independent),
                    spline_type,
                    None,
                )
            }
        };

    let control_points = resolve_points(&cp_refs, points)?;
    let weights = if let Some(rat) = record.partial(rational_name) {
        Some(
            rat.parameters
                .first()
                .and_then(real_list)
                .ok_or_else(|| format!("{rational_name}: missing real weights_data list"))?,
        )
    } else {
        None
    };

    let carrier_id = match kind {
        LocallyRefinedKind::Curve => Some(ids::data(kind!("curve"), id).to_string()),
        LocallyRefinedKind::Surface => Some(ids::data(kind!("surface"), id).to_string()),
        LocallyRefinedKind::Volume => None,
    };
    let rec_id = ids::data(kind!("locally_refined_spline"), id);
    let spline = StepLocallyRefinedSplineRecord {
        id: rec_id,
        source_entity: id,
        name,
        kind,
        carrier_id,
        spline_type,
        linearly_independent,
        self_intersect,
        axes,
        control_points,
        scaling_factors,
        weights,
        associated_faces: Vec::new(),
        associated_pmi: Vec::new(),
    };
    let issues = spline.validate();
    if !issues.is_empty() {
        let joined = issues
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ");
        return Err(joined);
    }
    Ok((spline, referenced_bases))
}

/// Decodes AP242 locally refined spline curves, surfaces, and volumes from
/// `exchange`, registering valid curves/surfaces in `ir.geometry` while
/// isolating invalid items with their exact entity id and field position.
pub(super) fn decode_carriers(
    exchange: &Exchange,
    points: &BTreeMap<u64, FinitePoint3>,
    ir: &mut CadIr,
    typed: &mut Claims,
    losses: &mut Vec<LossNote>,
) -> LocallyRefinedDecodeOutput {
    let mut output = LocallyRefinedDecodeOutput {
        records: Vec::new(),
        invalid_curves: BTreeMap::new(),
        invalid_surfaces: BTreeMap::new(),
    };

    let has_any = exchange.has_entity("LOCAL_B_SPLINE")
        || exchange.has_entity("LOCALLY_REFINED_SPLINE_CURVE")
        || exchange.has_entity("LOCALLY_REFINED_SPLINE_SURFACE")
        || exchange.has_entity("LOCALLY_REFINED_SPLINE_VOLUME");
    if !has_any {
        return output;
    }

    // Warn when the declared schema lacks locally refined spline entities
    // (AP242 Edition 1, AP203, AP214), while still decoding valid items.
    let declared_dialect = crate::dialect::StepDialect::classify(exchange);
    let dialect_id = declared_dialect.dialect();
    if dialect_id == &crate::dialect::registry_ids::STEP_AP242_E1
        || dialect_id == &crate::dialect::registry_ids::STEP_AP203_E1
        || dialect_id == &crate::dialect::registry_ids::STEP_AP203_E2
        || dialect_id == &crate::dialect::registry_ids::STEP_AP214
    {
        losses.push(StepLossCode::LocallyRefinedSplineSchemaMismatch.note(format!(
            "declared schema '{}' does not define LOCALLY_REFINED_SPLINE_* or LOCAL_B_SPLINE entities",
            dialect_id.as_str()
        )));
    }

    let mut bases = BTreeMap::new();
    let mut base_errors = BTreeMap::new();
    for (id, record) in exchange.entities("LOCAL_B_SPLINE") {
        match parse_local_b_spline(id, record, exchange) {
            Ok(basis) => {
                bases.insert(id, basis);
            }
            Err(err) => {
                base_errors.insert(id, err);
            }
        }
    }

    let families = [
        (LocallyRefinedKind::Curve, "LOCALLY_REFINED_SPLINE_CURVE"),
        (
            LocallyRefinedKind::Surface,
            "LOCALLY_REFINED_SPLINE_SURFACE",
        ),
        (LocallyRefinedKind::Volume, "LOCALLY_REFINED_SPLINE_VOLUME"),
    ];
    for (kind, entity_name) in families {
        for (id, record) in exchange.entities(entity_name) {
            if record.partial(entity_name).is_none() {
                continue;
            }
            match parse_spline_record(id, record, kind, exchange, &bases, &base_errors, points) {
                Ok((spline, referenced_bases)) => {
                    typed.insert(id);
                    for basis_id in referenced_bases {
                        typed.insert(basis_id);
                    }
                    match kind {
                        LocallyRefinedKind::Curve => {
                            let solved = spline.to_exact_nurbs_curve().map_or(
                                SolvedCurveGeometry::Unknown { record: None },
                                SolvedCurveGeometry::Nurbs,
                            );
                            ir.geometry.curves.push(Curve::new(
                                CurveId::from(ids::data(kind!("curve"), id)),
                                CurveGeometry::Solved(solved),
                            ));
                        }
                        LocallyRefinedKind::Surface => {
                            let solved = spline.to_exact_nurbs_surface().map_or(
                                SolvedSurfaceGeometry::Unknown { record: None },
                                SolvedSurfaceGeometry::Nurbs,
                            );
                            ir.geometry.surfaces.push(Surface::new(
                                SurfaceId::from(ids::data(kind!("surface"), id)),
                                SurfaceGeometry::Solved(solved),
                            ));
                        }
                        LocallyRefinedKind::Volume => {}
                    }
                    output.records.push(spline);
                }
                Err(detail) => {
                    let note = StepLossCode::LocallyRefinedSplineInvalid
                        .note(format!("{entity_name} #{id} rejected: {detail}"));
                    losses.push(note.clone());
                    match kind {
                        LocallyRefinedKind::Curve => {
                            output.invalid_curves.insert(id, (Cause::Unreadable, note));
                        }
                        LocallyRefinedKind::Surface => {
                            output
                                .invalid_surfaces
                                .insert(id, (Cause::Unreadable, note));
                        }
                        LocallyRefinedKind::Volume => {}
                    }
                }
            }
        }
    }

    output
}

/// Populates `associated_faces` and `associated_pmi` on decoded locally refined
/// spline records from the final IR topology and PMI arenas.
pub(super) fn attach_associations(records: &mut [StepLocallyRefinedSplineRecord], ir: &CadIr) {
    if records.is_empty() {
        return;
    }
    let mut faces_by_surface: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for face in &ir.geometry.faces {
        faces_by_surface
            .entry(face.surface.as_str())
            .or_default()
            .push(face.id.as_str().to_owned());
    }
    let mut pmi_by_face: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut pmi_by_curve: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut pmi_by_surface: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for pmi in &ir.model.pmi {
        for target in &pmi.targets {
            match &target.entity {
                cadmpeg_ir::pmi::PmiTarget::Face { face } => {
                    pmi_by_face
                        .entry(face.as_str())
                        .or_default()
                        .push(pmi.id.as_str().to_owned());
                }
                cadmpeg_ir::pmi::PmiTarget::Surface { surface } => {
                    pmi_by_surface
                        .entry(surface.as_str())
                        .or_default()
                        .push(pmi.id.as_str().to_owned());
                }
                cadmpeg_ir::pmi::PmiTarget::Curve { curve } => {
                    pmi_by_curve
                        .entry(curve.as_str())
                        .or_default()
                        .push(pmi.id.as_str().to_owned());
                }
                _ => {}
            }
        }
    }
    for record in records {
        let Some(carrier_id) = record.carrier_id.as_deref() else {
            continue;
        };
        let mut pmi_ids = BTreeSet::new();
        match record.kind {
            LocallyRefinedKind::Surface => {
                if let Some(faces) = faces_by_surface.get(carrier_id) {
                    record.associated_faces = faces.clone();
                    for face in faces {
                        if let Some(pmis) = pmi_by_face.get(face.as_str()) {
                            pmi_ids.extend(pmis.iter().cloned());
                        }
                    }
                }
                if let Some(pmis) = pmi_by_surface.get(carrier_id) {
                    pmi_ids.extend(pmis.iter().cloned());
                }
            }
            LocallyRefinedKind::Curve => {
                if let Some(pmis) = pmi_by_curve.get(carrier_id) {
                    pmi_ids.extend(pmis.iter().cloned());
                }
            }
            LocallyRefinedKind::Volume => {}
        }
        record.associated_pmi = pmi_ids.into_iter().collect();
    }
}

/// Stores decoded locally refined splines in the `step` native namespace.
pub(super) fn store_native(
    ir: &mut CadIr,
    token: cadmpeg_ir::native::NativeToken,
    records: &[StepLocallyRefinedSplineRecord],
    ctx: &DecodeContext<'_>,
) -> Result<(), CodecError> {
    if records.is_empty() || !ctx.wants_native(crate::dialect::registry_ids::FORMAT) {
        return Ok(());
    }
    ir.native.own_mut(token).set_arena(
        ctx,
        crate::native::LOCALLY_REFINED_SPLINES_ARENA,
        records,
    )?;
    Ok(())
}
