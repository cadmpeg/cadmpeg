// SPDX-License-Identifier: Apache-2.0
//! Points, lines, and the support chart of an admitted sketch.
//!
//! The roster is the resolved references of the object record a compact
//! sketch names, in payload order, keeping the first occurrence of each
//! entity. A point, line, or support transfers only when its value payload
//! is one numeric packet of the layout `catia.md` §7.3 states for that class.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::units::FinitePoint2;

use super::record::{SketchCurve, SketchFrame, SketchRecord};
use crate::checked::{ExactDeviation, ExactHypotUnitVector3, UnitFrame3, UnitVector2};
use crate::design_feature::DesignFeatureTransfer;
use crate::ids::neutral_history_id;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::paired_records::PairedRecords;
use crate::native::{CatiaNative, CatiaObjectRecord};

const POINT_TYPE: u16 = 0x07e4;
const LINE_TYPE: u16 = 0x07e4;
const CHART_TYPE: u16 = 0x07e0;

/// Read point and line curves, and a support chart where the nine-control
/// program did not place the sketch.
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
    let records = object_records(&objects);
    for sketch in feature_transfer.sketches_mut() {
        let Some(object) = records.get(sketch.native_ref.as_str()).copied() else {
            continue;
        };
        if !graph_scope.contains(object.parent.as_str()) {
            continue;
        }
        read_roster(sketch, object, object.parent.as_str(), &pairs);
    }
}

fn object_records<'a>(
    objects: &[&'a CatiaObjectRecord],
) -> HashMap<&'a str, &'a CatiaObjectRecord> {
    let mut records = HashMap::new();
    let mut ambiguous = HashSet::new();
    for record in objects {
        if records.insert(record.id.as_str(), *record).is_some() {
            ambiguous.insert(record.id.as_str());
        }
    }
    for id in ambiguous {
        records.remove(id);
    }
    records
}

fn read_roster(
    sketch: &mut SketchRecord,
    object: &CatiaObjectRecord,
    graph: &str,
    pairs: &PairedRecords<'_, '_>,
) {
    let mut seen = HashSet::new();
    let mut curves = Vec::new();
    let mut charts = Vec::new();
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
        match name {
            "SketchSupport" => {
                if let Some(frame) = chart(entity) {
                    charts.push(frame);
                }
            }
            "2DPoint" => {
                if let Some(curve) = point(entity) {
                    push_curve(&mut curves, sketch, entity, curve);
                }
            }
            "2DLine" => {
                if let Some(curve) = line(entity) {
                    push_curve(&mut curves, sketch, entity, curve);
                }
            }
            _ => {}
        }
    }
    if sketch.frame.is_none() {
        if let [frame] = charts.as_slice() {
            sketch.frame = Some(*frame);
        }
    }
    // Construction, profile membership, and every roster class other than a
    // point or a line stay unread, so the sketch keeps the entity loss.
    sketch.geometry_unread = true;
    sketch.curves = curves;
}

/// One roster record can belong to more than one sketch. Each sketch states
/// its own entity, so the identity joins the sketch key with the record key.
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

fn point(entity: &CatiaEntityRecord) -> Option<PlanarCurve> {
    let values = packet::<2>(entity.value_payload(), POINT_TYPE, 3)?;
    Some(PlanarCurve::Point(FinitePoint2::new(Point2::new(
        values[0], values[1],
    ))?))
}

fn line(entity: &CatiaEntityRecord) -> Option<PlanarCurve> {
    let values = packet::<7>(entity.value_payload(), LINE_TYPE, 8)?;
    let direction = UnitVector2::<ExactDeviation>::from_hypot([values[2], values[3]])?;
    let interval = IncreasingParameterInterval::new([values[4], values[5]])?;
    (values[6] == 1.0).then_some(())?;
    let [du, dv] = direction.get();
    let [t0, t1] = interval.endpoints();
    let start = FinitePoint2::new(Point2::new(values[0] + t0 * du, values[1] + t0 * dv))?;
    let end = FinitePoint2::new(Point2::new(values[0] + t1 * du, values[1] + t1 * dv))?;
    Some(PlanarCurve::Line { start, end })
}

fn chart(entity: &CatiaEntityRecord) -> Option<SketchFrame> {
    let values = packet::<9>(entity.value_payload(), CHART_TYPE, 10)?;
    let horizontal = ExactHypotUnitVector3::new([values[0], values[1], values[2]])?;
    let vertical = ExactHypotUnitVector3::new([values[3], values[4], values[5]])?;
    let normal = Vector3::from(horizontal.get()).cross(Vector3::from(vertical.get()));
    let normal = ExactHypotUnitVector3::new([normal.x, normal.y, normal.z])?;
    UnitFrame3::<ExactDeviation, crate::checked::HypotLength>::right_handed(
        normal, horizontal, vertical,
    )?;
    Some(SketchFrame {
        origin: Point3::new(values[6], values[7], values[8]),
        u_axis: Vector3::from(horizontal.get()),
        normal: Vector3::from(normal.get()),
    })
}

/// The one numeric packet of this type and layout in the value payload.
///
/// The packet is `E8 <type:u16le> 37 <80+layout> 81` and `N` scalars, closed
/// by `FE`. Each scalar is `E6 <f64le>`, `E7` (one), `E8` (zero), or `E9`
/// (negative one). It stands at payload offset zero or immediately after a
/// schema selector and a counter. A second packet of the same type and
/// layout leaves the value unread.
fn packet<const N: usize>(payload: &[u8], value_type: u16, layout: u8) -> Option<[f64; N]> {
    let mut found = None;
    let mut at = 0;
    while at + 6 <= payload.len() {
        if header_at(payload, at, value_type, layout) && framed(payload, at) {
            if let Some((values, end)) = scalars::<N>(payload, at + 6) {
                if found.is_some() {
                    return None;
                }
                found = Some(values);
                at = end;
                continue;
            }
        }
        at += 1;
    }
    found
}

fn header_at(payload: &[u8], at: usize, value_type: u16, layout: u8) -> bool {
    let kind = payload
        .get(at + 1..at + 3)
        .and_then(|bytes| bytes.try_into().ok())
        .map(u16::from_le_bytes);
    payload.get(at) == Some(&0xe8)
        && kind == Some(value_type)
        && payload.get(at + 3) == Some(&0x37)
        && payload.get(at + 4) == Some(&(0x80 + layout))
        && payload.get(at + 5) == Some(&0x81)
}

fn framed(payload: &[u8], at: usize) -> bool {
    at == 0 || field_prefix(payload, at)
}

/// A schema selector and one counter end at `at`.
fn field_prefix(payload: &[u8], at: usize) -> bool {
    if at >= 2 && (0x81..=0xd0).contains(&payload[at - 1]) && selector_ends(payload, at - 1) {
        return true;
    }
    if at >= 3 && (0xd1..=0xe4).contains(&payload[at - 2]) && selector_ends(payload, at - 2) {
        return true;
    }
    at >= 6 && payload[at - 5] == 0x80 && selector_ends(payload, at - 5)
}

fn selector_ends(payload: &[u8], end: usize) -> bool {
    (end >= 1 && (0x34..=0xe4).contains(&payload[end - 1]))
        || (end >= 5 && payload[end - 5] == 0x32)
}

fn scalars<const N: usize>(payload: &[u8], mut at: usize) -> Option<([f64; N], usize)> {
    let mut values = [0.0; N];
    for value in &mut values {
        match payload.get(at)? {
            0xe6 => {
                let end = at.checked_add(9)?;
                let bits = u64::from_le_bytes(payload.get(at + 1..end)?.try_into().ok()?);
                let number = f64::from_bits(bits);
                if !number.is_finite() {
                    return None;
                }
                *value = number;
                at = end;
            }
            0xe7 => {
                *value = 1.0;
                at += 1;
            }
            0xe8 => {
                *value = 0.0;
                at += 1;
            }
            0xe9 => {
                *value = -1.0;
                at += 1;
            }
            _ => return None,
        }
    }
    (*payload.get(at)? == 0xfe).then_some((values, at + 1))
}
