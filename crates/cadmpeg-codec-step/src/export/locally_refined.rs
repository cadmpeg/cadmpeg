// SPDX-License-Identifier: Apache-2.0
//! STEP Part 21 exporter for AP242 locally refined splines (`LOCAL_B_SPLINE`,
//! `LOCALLY_REFINED_SPLINE_{CURVE,SURFACE,VOLUME}`, and their
//! `RATIONAL_LOCALLY_REFINED_SPLINE_*` subtypes).
//!
//! On AP242 Editions 2 and 3, records are regenerated directly from
//! `native.step.locally_refined_splines` with fresh Part 21 entity numbers,
//! preserving local knot indices, multiplicities, per-basis scaling factors,
//! independent rational weights, domain, spline type, linearity/closed flags,
//! and face/trim/PMI associations.
//!
//! On schemas lacking local spline entities (AP242 Edition 1, AP203, AP214),
//! loss of local-spline editability is reported distinctly from measured shape
//! deviation, volumes are omitted with an explicit three-axis loss note, and
//! lossy transfer is refused when `refuse_lossy_local_splines` is requested.

use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeNamespace;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::StepSchema;
use crate::geometry;
use crate::locally_refined::{
    LocalBSplineBasis, LocallyRefinedKind, StepLocallyRefinedSplineRecord,
};
use crate::loss::StepLossCode;
use crate::writer::{push_refs, string, Ref, StepEmit};

/// Loads typed locally refined spline records from the `step` native namespace.
pub(crate) fn load_records(
    namespace: Option<&NativeNamespace>,
) -> Vec<StepLocallyRefinedSplineRecord> {
    let Some(arena) = namespace.and_then(|ns| {
        ns.arenas()
            .get(crate::native::LOCALLY_REFINED_SPLINES_ARENA)
    }) else {
        return Vec::new();
    };
    arena
        .iter()
        .filter_map(|record| {
            cadmpeg_core::serde_erase::json::to_value(record)
                .ok()
                .and_then(|value| {
                    cadmpeg_core::serde_erase::json::from_value::<StepLocallyRefinedSplineRecord>(
                        value,
                    )
                    .ok()
                })
        })
        .collect()
}

/// Validates export compatibility for locally refined splines against `schema`.
///
/// Returns an explicit error when `refuse_lossy_local_splines` is enabled and
/// any record cannot be written losslessly into `schema`.
pub(crate) fn plan_losses(
    records: &[StepLocallyRefinedSplineRecord],
    schema: StepSchema,
    refuse_lossy: bool,
) -> Result<Vec<LossNote>, CodecError> {
    if records.is_empty() || schema.supports_locally_refined_splines() {
        return Ok(Vec::new());
    }
    let mut losses = Vec::new();
    let mut refusal_reasons = Vec::new();
    for record in records {
        let issues = record.validate();
        if !issues.is_empty() {
            let detail = issues
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ");
            let msg = format!(
                "{} '{}' ({}) is invalid and cannot be exported: {detail}",
                record.kind.entity_name(),
                record.name,
                record.id
            );
            losses.push(StepLossCode::LocallyRefinedSplineInvalid.note(msg.clone()));
            refusal_reasons.push(msg);
            continue;
        }
        match record.kind {
            LocallyRefinedKind::Volume => {
                let msg = format!(
                    "LOCALLY_REFINED_SPLINE_VOLUME '{}' ({}) cannot be exported to {}: \
                     schema lacks local spline volume entities; all three parameter axes (u, v, w) \
                     and interior mapping are omitted",
                    record.name,
                    record.id,
                    schema.id()
                );
                losses.push(StepLossCode::LocallyRefinedSplineVolumeOmitted.note(msg.clone()));
                refusal_reasons.push(msg);
            }
            LocallyRefinedKind::Curve => {
                let edit_msg = format!(
                    "LOCALLY_REFINED_SPLINE_CURVE '{}' ({}) loses local-spline editability on export to {}: \
                     target schema lacks LOCAL_B_SPLINE, local knot references, scaling factors, and independent weights",
                    record.name,
                    record.id,
                    schema.id()
                );
                losses
                    .push(StepLossCode::LocallyRefinedSplineEditabilityLost.note(edit_msg.clone()));
                refusal_reasons.push(edit_msg);
                if let Some(nurbs) = record
                    .to_exact_nurbs_curve()
                    .or_else(|| record.to_shape_preserving_nurbs_curve())
                {
                    let dev = record.max_curve_deviation(&nurbs, 32);
                    let dev_msg = match dev {
                        Some(d) => format!(
                            "LOCALLY_REFINED_SPLINE_CURVE '{}' ({}) fallback B_SPLINE_CURVE_WITH_KNOTS \
                             measured shape deviation: {d:.6e} mm",
                            record.name, record.id
                        ),
                        None => format!(
                            "LOCALLY_REFINED_SPLINE_CURVE '{}' ({}) fallback B_SPLINE_CURVE_WITH_KNOTS \
                             shape deviation could not be sampled",
                            record.name, record.id
                        ),
                    };
                    losses.push(StepLossCode::LocallyRefinedSplineShapeDeviation.note(dev_msg));
                } else {
                    losses.push(StepLossCode::LocallyRefinedSplineShapeDeviation.note(format!(
                        "LOCALLY_REFINED_SPLINE_CURVE '{}' ({}) has no exact or tensor-product fallback in {}",
                        record.name,
                        record.id,
                        schema.id()
                    )));
                }
            }
            LocallyRefinedKind::Surface => {
                let edit_msg = format!(
                    "LOCALLY_REFINED_SPLINE_SURFACE '{}' ({}) loses local-spline editability on export to {}: \
                     target schema lacks LOCAL_B_SPLINE, local knot references, scaling factors, and independent weights",
                    record.name,
                    record.id,
                    schema.id()
                );
                losses
                    .push(StepLossCode::LocallyRefinedSplineEditabilityLost.note(edit_msg.clone()));
                refusal_reasons.push(edit_msg);
                if let Some(nurbs) = record
                    .to_exact_nurbs_surface()
                    .or_else(|| record.to_shape_preserving_nurbs_surface())
                {
                    let dev = record.max_surface_deviation(&nurbs, 16);
                    let dev_msg = match dev {
                        Some(d) => format!(
                            "LOCALLY_REFINED_SPLINE_SURFACE '{}' ({}) fallback B_SPLINE_SURFACE_WITH_KNOTS \
                             measured shape deviation: {d:.6e} mm",
                            record.name, record.id
                        ),
                        None => format!(
                            "LOCALLY_REFINED_SPLINE_SURFACE '{}' ({}) fallback B_SPLINE_SURFACE_WITH_KNOTS \
                             shape deviation could not be sampled",
                            record.name, record.id
                        ),
                    };
                    losses.push(StepLossCode::LocallyRefinedSplineShapeDeviation.note(dev_msg));
                } else {
                    losses.push(StepLossCode::LocallyRefinedSplineShapeDeviation.note(format!(
                        "LOCALLY_REFINED_SPLINE_SURFACE '{}' ({}) has no exact or tensor-product fallback in {}",
                        record.name,
                        record.id,
                        schema.id()
                    )));
                }
            }
        }
    }
    if refuse_lossy && !refusal_reasons.is_empty() {
        return Err(CodecError::InvalidInput(format!(
            "refusing lossy transfer of locally refined spline(s) to {}: {}",
            schema.id(),
            refusal_reasons.join(" | ")
        )));
    }
    Ok(losses)
}

fn push_logical(out: &mut String, flag: Option<bool>) {
    out.push_str(match flag {
        Some(true) => ".T.",
        Some(false) => ".F.",
        None => ".U.",
    });
}

fn push_ints(out: &mut String, values: &[i64]) {
    let mut buf = itoa::Buffer::new();
    out.push('(');
    for (idx, val) in values.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(buf.format(*val));
    }
    out.push(')');
}

fn push_reals(out: &mut String, values: &[f64]) {
    out.push('(');
    for (idx, val) in values.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        crate::writer::Emitter::push_real(out, *val);
    }
    out.push(')');
}

fn emit_local_basis(emitter: &mut impl StepEmit, basis: &LocalBSplineBasis) -> Ref {
    let mut args = String::new();
    args.push_str(&string(&basis.name));
    args.push(',');
    args.push_str(itoa::Buffer::new().format(basis.degree));
    args.push(',');
    push_ints(&mut args, &basis.knots);
    args.push(',');
    push_ints(&mut args, &basis.multiplicities);
    emitter.emit_with("LOCAL_B_SPLINE", |out| {
        out.push_str("LOCAL_B_SPLINE(");
        out.push_str(&args);
        out.push(')');
    })
}

/// Emits a validated `StepLocallyRefinedSplineRecord` as Part 21 entities
/// with fresh instance numbers.
pub(super) fn emit_record(
    emitter: &mut impl StepEmit,
    record: &StepLocallyRefinedSplineRecord,
) -> Option<Ref> {
    if !record.validate().is_empty() {
        return None;
    }
    let cp_refs: Vec<Ref> = record
        .control_points
        .iter()
        .map(|&p| geometry::point(emitter, cadmpeg_ir::math::Point3::new(p[0], p[1], p[2])))
        .collect();
    let basis_refs: Vec<Vec<Ref>> = record
        .axes
        .iter()
        .map(|axis| {
            axis.b_splines
                .iter()
                .map(|basis| emit_local_basis(emitter, basis))
                .collect()
        })
        .collect();
    let rational = record.weights.as_deref();
    let complex = rational.is_some();

    let mut body = String::new();
    if complex {
        body.push_str("( ");
        match record.kind {
            LocallyRefinedKind::Curve => {
                body.push_str("BOUNDED_CURVE() CURVE() GEOMETRIC_REPRESENTATION_ITEM() LOCALLY_REFINED_SPLINE_CURVE(");
            }
            LocallyRefinedKind::Surface => {
                body.push_str("BOUNDED_SURFACE() GEOMETRIC_REPRESENTATION_ITEM() LOCALLY_REFINED_SPLINE_SURFACE(");
            }
            LocallyRefinedKind::Volume => {
                body.push_str("GEOMETRIC_REPRESENTATION_ITEM() LOCALLY_REFINED_SPLINE_VOLUME(");
            }
        }
    } else {
        body.push_str(&string(&record.name));
        body.push(',');
    }

    match record.kind {
        LocallyRefinedKind::Curve => {
            push_refs(&mut body, &basis_refs[0]);
            body.push(',');
            push_reals(&mut body, &record.axes[0].knot_values);
            body.push(',');
            push_refs(&mut body, &cp_refs);
            body.push(',');
            push_reals(&mut body, &record.scaling_factors);
            body.push(',');
            push_logical(&mut body, record.axes[0].closed);
            body.push_str(",.");
            body.push_str(record.spline_type.token());
            body.push_str(".,");
            push_logical(&mut body, record.self_intersect);
            body.push(',');
            push_reals(&mut body, &record.axes[0].domain);
        }
        LocallyRefinedKind::Surface => {
            push_refs(&mut body, &basis_refs[0]);
            body.push(',');
            push_refs(&mut body, &basis_refs[1]);
            body.push(',');
            push_reals(&mut body, &record.axes[0].knot_values);
            body.push(',');
            push_reals(&mut body, &record.axes[1].knot_values);
            body.push(',');
            push_refs(&mut body, &cp_refs);
            body.push(',');
            push_reals(&mut body, &record.scaling_factors);
            let lin = record
                .linearly_independent
                .unwrap_or(crate::locally_refined::LinearlyIndependentKind::NotTested);
            body.push_str(",.");
            body.push_str(lin.token());
            body.push_str(".,.");
            body.push_str(record.spline_type.token());
            body.push_str(".,");
            push_logical(&mut body, record.self_intersect);
            body.push(',');
            push_logical(&mut body, record.axes[0].closed);
            body.push(',');
            push_logical(&mut body, record.axes[1].closed);
            body.push_str(",(");
            push_reals(&mut body, &record.axes[0].domain);
            body.push(',');
            push_reals(&mut body, &record.axes[1].domain);
            body.push(')');
        }
        LocallyRefinedKind::Volume => {
            push_refs(&mut body, &basis_refs[0]);
            body.push(',');
            push_refs(&mut body, &basis_refs[1]);
            body.push(',');
            push_refs(&mut body, &basis_refs[2]);
            body.push(',');
            push_reals(&mut body, &record.axes[0].knot_values);
            body.push(',');
            push_reals(&mut body, &record.axes[1].knot_values);
            body.push(',');
            push_reals(&mut body, &record.axes[2].knot_values);
            body.push(',');
            push_refs(&mut body, &cp_refs);
            body.push(',');
            push_reals(&mut body, &record.scaling_factors);
            let lin = record
                .linearly_independent
                .unwrap_or(crate::locally_refined::LinearlyIndependentKind::NotTested);
            body.push_str(",.");
            body.push_str(lin.token());
            body.push_str(".,.");
            body.push_str(record.spline_type.token());
            body.push_str(".,(");
            push_reals(&mut body, &record.axes[0].domain);
            body.push(',');
            push_reals(&mut body, &record.axes[1].domain);
            body.push(',');
            push_reals(&mut body, &record.axes[2].domain);
            body.push(')');
        }
    }

    if let Some(weights) = rational {
        body.push_str(") ");
        body.push_str(record.kind.rational_entity_name());
        body.push('(');
        push_reals(&mut body, weights);
        body.push_str(") REPRESENTATION_ITEM(");
        body.push_str(&string(&record.name));
        body.push(')');
        match record.kind {
            LocallyRefinedKind::Curve => {}
            LocallyRefinedKind::Surface => body.push_str(" SURFACE()"),
            LocallyRefinedKind::Volume => body.push_str(" VOLUME()"),
        }
        body.push_str(" )");
        let tally = record.kind.entity_name();
        Some(emitter.emit_with(tally, |out| out.push_str(&body)))
    } else {
        let tally = record.kind.entity_name();
        Some(emitter.emit_with(tally, |out| {
            out.push_str(tally);
            out.push('(');
            out.push_str(&body);
            out.push(')');
        }))
    }
}
