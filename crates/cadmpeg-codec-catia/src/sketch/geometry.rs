// SPDX-License-Identifier: Apache-2.0
//! Sketch-coordinate curves of an admitted compact sketch.
//!
//! The roster is the resolved references of the compact sketch's paired
//! object record, in payload order, keeping the first occurrence of each
//! entity. A point, line, or circle transfers only when its value payload
//! holds one numeric packet of the layout `catia.md` §7.3 states for that
//! class. The curves stay in sketch coordinates. A support chart does not
//! place them.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;

use super::record::{SketchCurve, SketchRecord};
use crate::checked::RelaxedUnitVector2;
use crate::design_feature::DesignFeatureTransfer;
use crate::ids::neutral_history_id;
use crate::native::entity_record::{CatiaEntityRecord, CatiaEntityRecordBody};
use crate::native::paired_records::PairedRecords;
use crate::native::{CatiaDesignObject, CatiaNative, CatiaObjectRecord};
use crate::wire::bytes::f64_le;

const CURVE_TYPE: u16 = 0x07e4;
const POINT_LAYOUT: u8 = 3;
const CURVE_LAYOUT: u8 = 8;
const FULL_TURN: f64 = std::f64::consts::TAU;
/// A stored span within this of one full turn is a circle.
const FULL_TURN_EPS: f64 = 1.0e-9;

/// Read point, line, and circle curves of each admitted compact sketch.
pub(crate) fn transfer(
    native: &CatiaNative,
    feature_transfer: &mut DesignFeatureTransfer,
    graph_scope: &crate::decode::ModelingGraphScope,
) {
    let objects = native
        .object_graphs
        .iter()
        .flat_map(|graph| &graph.records)
        .collect::<Vec<_>>();
    let pairs = PairedRecords::new(&native.entity_records, &objects);
    let records = unique_records(
        objects
            .iter()
            .copied()
            .map(|record| (record.id.as_str(), record)),
    );
    let design_objects = unique_records(
        native
            .design_objects
            .iter()
            .map(|object| (object.id.as_str(), object)),
    );
    for sketch in feature_transfer.sketches_mut() {
        let Some(object) = roster_record(sketch, &records, &design_objects) else {
            continue;
        };
        if !graph_scope.contains(object.parent.as_str()) {
            continue;
        }
        read_roster(sketch, object, object.parent.as_str(), &pairs);
    }
}

pub(super) fn unique_records<'a, K: Copy + Eq + std::hash::Hash, T>(
    items: impl Iterator<Item = (K, &'a T)>,
) -> HashMap<K, &'a T> {
    let mut records = HashMap::new();
    let mut ambiguous = HashSet::new();
    for (id, item) in items {
        if records.insert(id, item).is_some() {
            ambiguous.insert(id);
        }
    }
    for id in ambiguous {
        records.remove(&id);
    }
    records
}

pub(super) fn roster_record<'a>(
    sketch: &SketchRecord,
    records: &HashMap<&str, &'a CatiaObjectRecord>,
    design_objects: &HashMap<&str, &CatiaDesignObject>,
) -> Option<&'a CatiaObjectRecord> {
    if !sketch.compact {
        return None;
    }
    if let Some(record) = records.get(sketch.native_ref.as_str()).copied() {
        return Some(record);
    }
    let object = design_objects.get(sketch.native_ref.as_str()).copied()?;
    records.get(object.owner_record.as_deref()?).copied()
}

fn read_roster(
    sketch: &mut SketchRecord,
    object: &CatiaObjectRecord,
    graph: &str,
    pairs: &PairedRecords<'_, '_>,
) {
    let mut seen = HashSet::new();
    let mut curves = Vec::new();
    for reference in &object.references {
        let entity_id = reference.entity_id();
        if !seen.insert(entity_id) {
            continue;
        }
        let Some(target) = reference.target() else {
            continue;
        };
        let Some((entity, record)) = pairs.pair(graph, entity_id) else {
            continue;
        };
        if record.id != target || record.parent != graph {
            continue;
        }
        let Some(name) = entity
            .compact_class
            .as_ref()
            .map(|class| class.name.as_str())
        else {
            continue;
        };
        let curve = match name {
            "2DPoint" => point(entity),
            "2DLine" => line(entity),
            "2DCircle" => circle(entity),
            _ => None,
        };
        if let Some(curve) = curve {
            push_curve(&mut curves, sketch, entity, curve);
        }
    }
    sketch.curves = curves;
}

fn push_curve(
    curves: &mut Vec<SketchCurve>,
    sketch: &SketchRecord,
    entity: &CatiaEntityRecord,
    curve: PlanarCurve,
) {
    let Some(sketch_key) = sketch.id.as_str().split_once('#').map(|(_, key)| key) else {
        return;
    };
    let Some(entity_key) = entity.id.split_once('#').map(|(_, key)| key) else {
        return;
    };
    let Ok(id) = neutral_history_id(
        &format!("catia:outer:entity-record#{sketch_key}:{entity_key}"),
        &cadmpeg_ir::identity_component!("sketch-entity"),
    ) else {
        return;
    };
    curves.push(SketchCurve {
        id: SketchEntityId::from(id),
        native_ref: entity.id.clone(),
        curve,
    });
}

fn payload(entity: &CatiaEntityRecord) -> &[u8] {
    match &entity.body {
        CatiaEntityRecordBody::Inline(_) => &[],
        CatiaEntityRecordBody::Nested { value_payload, .. } => value_payload,
    }
}

fn point(entity: &CatiaEntityRecord) -> Option<PlanarCurve> {
    point_from_payload(payload(entity))
}

fn line(entity: &CatiaEntityRecord) -> Option<PlanarCurve> {
    line_from_payload(payload(entity))
}

fn circle(entity: &CatiaEntityRecord) -> Option<PlanarCurve> {
    circle_from_payload(payload(entity))
}

fn point_from_payload(payload: &[u8]) -> Option<PlanarCurve> {
    let [origin_u, origin_v] = unique_scalars::<2>(payload, POINT_LAYOUT)?;
    Some(PlanarCurve::Point(FinitePoint2::from_coordinates(
        origin_u, origin_v,
    )))
}

fn line_from_payload(payload: &[u8]) -> Option<PlanarCurve> {
    let [origin_u, origin_v, dir_u, dir_v, bound0, bound1, marker] =
        unique_scalars::<7>(payload, CURVE_LAYOUT)?;
    RelaxedUnitVector2::from_hypot([dir_u.get(), dir_v.get()])?;
    if marker.get() != 1.0 && marker.get() != -1.0 {
        return None;
    }
    if bound0.get() == bound1.get() {
        return None;
    }
    Some(PlanarCurve::Line {
        start: point_on_line(origin_u, origin_v, dir_u, dir_v, bound0)?,
        end: point_on_line(origin_u, origin_v, dir_u, dir_v, bound1)?,
    })
}

fn circle_from_payload(payload: &[u8]) -> Option<PlanarCurve> {
    let [center_u, center_v, rotation, radius, bound0, bound1, sense] =
        unique_scalars::<7>(payload, CURVE_LAYOUT)?;
    let radius = PositiveLength::from_assigned_real(radius)?;
    if sense.get() != 1.0 && sense.get() != -1.0 {
        return None;
    }
    let center = FinitePoint2::from_coordinates(center_u, center_v);
    let span = (bound1.get() - bound0.get()).abs();
    if (span - FULL_TURN).abs() <= FULL_TURN_EPS {
        return Some(PlanarCurve::Circle { center, radius });
    }
    if span == 0.0 || span > FULL_TURN + FULL_TURN_EPS {
        return None;
    }
    let start = Angle::new(bound0.get() + rotation.get())?;
    let end = Angle::new(bound1.get() + rotation.get())?;
    let (start, end) = if sense.get() < 0.0 {
        (end, start)
    } else {
        (start, end)
    };
    Some(PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    })
}

fn point_on_line(
    origin_u: FiniteReal,
    origin_v: FiniteReal,
    dir_u: FiniteReal,
    dir_v: FiniteReal,
    param: FiniteReal,
) -> Option<FinitePoint2> {
    let coord_u = FiniteReal::new(origin_u.get() + param.get() * dir_u.get())?;
    let coord_v = FiniteReal::new(origin_v.get() + param.get() * dir_v.get())?;
    Some(FinitePoint2::from_coordinates(coord_u, coord_v))
}

fn unique_scalars<const N: usize>(payload: &[u8], layout: u8) -> Option<[FiniteReal; N]> {
    let mut found = None;
    let mut at = 0;
    while at + 6 <= payload.len() {
        if let Some((values, end)) = packet_at::<N>(payload, at, layout) {
            if found.is_some() {
                return None;
            }
            found = Some(values);
            at = end;
            continue;
        }
        at += 1;
    }
    found
}

fn packet_at<const N: usize>(
    payload: &[u8],
    at: usize,
    layout: u8,
) -> Option<([FiniteReal; N], usize)> {
    (payload.get(at) == Some(&0xe8)).then_some(())?;
    (View::u16_le_at(payload, at + 1)? == CURVE_TYPE).then_some(())?;
    (payload.get(at + 3) == Some(&0x37)).then_some(())?;
    (payload.get(at + 4) == Some(&layout.checked_add(0x80)?)).then_some(())?;
    (payload.get(at + 5) == Some(&0x81)).then_some(())?;
    let mut cursor = at + 6;
    let mut values = [FiniteReal::ZERO; N];
    for value in &mut values {
        *value = scalar(payload, &mut cursor)?;
    }
    (payload.get(cursor) == Some(&0xfe)).then_some(())?;
    cursor += 1;
    while payload.get(cursor) == Some(&0xfe) {
        cursor += 1;
    }
    Some((values, cursor))
}

fn scalar(payload: &[u8], at: &mut usize) -> Option<FiniteReal> {
    match payload.get(*at)? {
        0xe6 => {
            let value = f64_le(payload, at.checked_add(1)?)?;
            *at = at.checked_add(9)?;
            Some(value)
        }
        0xe7 => {
            *at += 1;
            Some(FiniteReal::new(1.0)?)
        }
        0xe8 => {
            *at += 1;
            Some(FiniteReal::ZERO)
        }
        0xe9 => {
            *at += 1;
            Some(FiniteReal::NEG_ONE)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
