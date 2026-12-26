// SPDX-License-Identifier: Apache-2.0
//! The kernel curve that a reference body names, in the plane of its sketch.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{u64_from_index, unique_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;

use super::{MemberCurveBody, MemberCurveRecord};
use crate::kernel::KeyedCurve;
use crate::rse::{RseInventory, SegmentDescriptor, SegmentKind};
use crate::sketch::spline::{verify_endpoint_points, EPS_SPLINE_END_ON_POLE_CM};
use crate::sketch::{PmDcSketchEntity, PmDcSketchEntityKind, SketchInventory};

const MM_PER_CM: f64 = 10.0;
const EPS_REFERENT_IN_PLANE_CM: f64 = 1.0e-6;
const EPS_REFERENT_CLOSED_CM: f64 = 1.0e-6;

/// A planar curve in centimetres of the sketch plane, in the direction of its
/// kernel record.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Referent {
    pub(super) curve: PcurveNurbs,
    fit_tolerance_cm: f64,
}

/// Gives each reference body the curve its key names in the one kernel carrier
/// of its segment.
pub(crate) fn resolve_referents(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
    inventory: &mut SketchInventory,
) -> Result<(), CodecError> {
    let mut keys = HashMap::<String, BTreeSet<u32>>::new();
    for entity in &inventory.entities {
        if let Some(key) = reference_key(entity) {
            keys.entry(entity.identity.segment_token.as_str().to_owned())
                .or_default()
                .insert(key);
        }
    }
    if keys.is_empty() {
        return Ok(());
    }
    let mut curves = HashMap::new();
    for segment in &document.segments {
        let token = segment.pair.token.key().as_str();
        if let Some(keys) = keys.get(token) {
            curves.insert(token.to_owned(), segment_curves(ctx, segment, keys)?);
        }
    }
    attach(inventory, &curves);
    Ok(())
}

fn segment_curves(
    ctx: &DecodeContext<'_>,
    segment: &SegmentDescriptor<'_>,
    keys: &BTreeSet<u32>,
) -> Result<BTreeMap<u32, KeyedCurve>, CodecError> {
    let (SegmentKind::PmDc, Some(version), Some(table)) = (
        &segment.kind,
        segment.readable_version(),
        segment.record_table(),
    ) else {
        return Ok(BTreeMap::new());
    };
    let mut carriers = table
        .records
        .iter()
        .filter(|record| record.type_id == crate::kernel::KERNEL_RECORD_TYPE_ID);
    let (Some(record), None) = (carriers.next(), carriers.next()) else {
        return Ok(BTreeMap::new());
    };
    let Ok(carrier) = crate::kernel::parse_carrier(
        record.payload,
        segment.pair.token.key(),
        record.ordinal,
        record.payload_offset,
        version,
    ) else {
        return Ok(BTreeMap::new());
    };
    let Ok(header) = carrier.header.as_deref() else {
        return Ok(BTreeMap::new());
    };
    let read = ctx.scratch(carrier.bytes.window().len(), |scratch| {
        crate::kernel::keyed_curves(scratch, &carrier, header, keys)
    });
    let curves = match read {
        Ok(Ok(curves)) => curves,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Ok(Err(_)) | Err(_) => return Ok(BTreeMap::new()),
    };
    let pole_bytes = curves
        .values()
        .map(|keyed| size_of_val(keyed.curve.control_points().as_slice()))
        .sum::<usize>();
    ctx.retain_bytes(
        u64_from_index(pole_bytes),
        "keep Inventor sketch member referents",
    )?;
    Ok(curves)
}

pub(super) fn attach(
    inventory: &mut SketchInventory,
    curves: &HashMap<String, BTreeMap<u32, KeyedCurve>>,
) {
    let planes = {
        let transforms = unique_index(inventory.transforms.iter().map(|transform| {
            (
                (
                    transform.identity.segment_token.as_str(),
                    transform.identity.record_ordinal,
                ),
                transform,
            )
        }));
        unique_index(inventory.sketches.iter().filter_map(|sketch| {
            let token = sketch.identity.segment_token.as_str();
            let transform = transforms
                .get(&(token, sketch.transform.record_ordinal()?))
                .and_then(Option::as_ref)?;
            let to_plane = transform.matrix.placement()?.try_inverse_affine().ok()?;
            Some(((token.to_owned(), sketch.identity.record_ordinal), to_plane))
        }))
    };
    for entity in &mut inventory.entities {
        let (Some(key), Some(sketch)) = (reference_key(entity), entity.sketch.record_ordinal())
        else {
            continue;
        };
        let token = entity.identity.segment_token.as_str();
        let referent = curves
            .get(token)
            .and_then(|curves| curves.get(&key))
            .and_then(|keyed| {
                let to_plane = planes.get(&(token.to_owned(), sketch))?.as_ref()?;
                Some(Referent {
                    curve: in_plane(&keyed.curve, *to_plane)?,
                    fit_tolerance_cm: keyed.fit_tolerance_mm / MM_PER_CM,
                })
            });
        entity.edit(|entity| {
            if let PmDcSketchEntityKind::MemberCurve { data } = &mut entity.kind {
                data.referent = referent;
            }
        });
    }
}

fn reference_key(entity: &PmDcSketchEntity) -> Option<u32> {
    let PmDcSketchEntityKind::MemberCurve { data } = &entity.kind else {
        return None;
    };
    match data.body {
        MemberCurveBody::Reference { value } => Some(value),
        MemberCurveBody::Curve(_) => None,
    }
}

fn in_plane(curve: &NurbsCurve, to_plane: Transform) -> Option<PcurveNurbs> {
    let poles = curve
        .control_points()
        .into_iter()
        .map(|pole| {
            let local = to_plane.apply_point(pole.get())?.get();
            (local.z.abs() <= EPS_REFERENT_IN_PLANE_CM * MM_PER_CM)
                .then(|| Point2::new(local.x / MM_PER_CM, local.y / MM_PER_CM))
        })
        .collect::<Option<Vec<_>>>()?;
    PcurveNurbs::from_checked_lanes(
        curve.degree(),
        curve.knots().clone(),
        poles,
        curve.weights(),
        false,
    )
    .ok()
}

impl MemberCurveRecord {
    /// The referent whose ends lie on the first two point references within
    /// its stored fit tolerance.
    pub(super) fn referenced_curve(
        &self,
        entity: &PmDcSketchEntity,
        entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    ) -> Option<PcurveNurbs> {
        let fit = self.referent.as_ref()?.fit_tolerance_cm;
        self.referent_within(entity, entities, fit.max(EPS_SPLINE_END_ON_POLE_CM))
    }

    /// Whether only the fit tolerance puts the ends on the point references.
    pub(in crate::sketch) fn meets_its_ends_by_fit(
        &self,
        entity: &PmDcSketchEntity,
        entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
    ) -> bool {
        self.referenced_curve(entity, entities).is_some()
            && self
                .referent_within(entity, entities, EPS_SPLINE_END_ON_POLE_CM)
                .is_none()
    }

    fn referent_within(
        &self,
        entity: &PmDcSketchEntity,
        entities: &HashMap<(&str, u32), Option<&PmDcSketchEntity>>,
        tolerance_cm: f64,
    ) -> Option<PcurveNurbs> {
        let referent = self.referent.as_ref()?;
        let [first, last, ..] = self.points.references() else {
            return None;
        };
        let curve = if first == last {
            closed(&referent.curve)?
        } else {
            referent.curve.clone()
        };
        let meets = |curve: &PcurveNurbs| {
            let ends = ends(curve)?;
            let periodic = curve.periodic();
            verify_endpoint_points(
                entity,
                [*first, *last],
                ends,
                periodic,
                tolerance_cm,
                entities,
            )
            .ok()
        };
        if meets(&curve).is_some() {
            return Some(curve);
        }
        let mut reversed = curve;
        reversed.reverse_parameterization_in_range(FiniteReal::ZERO, FiniteReal::ZERO)?;
        meets(&reversed)?;
        Some(reversed)
    }
}

fn ends(curve: &PcurveNurbs) -> Option<[[FiniteReal; 2]; 2]> {
    let poles = curve.control_points();
    let at = |pole: &cadmpeg_ir::units::FinitePoint2| {
        let pole = pole.get();
        Some([FiniteReal::new(pole.u)?, FiniteReal::new(pole.v)?])
    };
    Some([at(poles.first()?)?, at(poles.last()?)?])
}

fn closed(curve: &PcurveNurbs) -> Option<PcurveNurbs> {
    let mut poles = curve.control_points();
    let [first, last] = [poles.first()?.get(), poles.last()?.get()];
    if (first.u - last.u).hypot(first.v - last.v) > EPS_REFERENT_CLOSED_CM {
        return None;
    }
    *poles.last_mut()? = *poles.first()?;
    PcurveNurbs::from_checked_lanes(
        curve.degree(),
        curve.knots().clone(),
        poles,
        curve.weights(),
        true,
    )
    .ok()
}

#[cfg(test)]
pub(crate) mod tests;
