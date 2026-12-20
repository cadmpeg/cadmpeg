// SPDX-License-Identifier: Apache-2.0
//! The support chart of an admitted sketch.
//!
//! The roster is the resolved references of the object record a compact
//! sketch names, in payload order, keeping the first occurrence of each
//! entity. A support chart places the sketch frame when its value payload is
//! one numeric packet of the layout `catia.md` §7.3 states. Point and line
//! packets stay native: the chart does not assign their model coordinates.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::math::{Point3, Vector3};

use cadmpeg_core::decode::View;

use super::record::{SketchFrame, SketchRecord};
use crate::checked::{ExactDeviation, ExactHypotUnitVector3, UnitFrame3};
use crate::design_feature::DesignFeatureTransfer;
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::paired_records::PairedRecords;
use crate::native::{CatiaNative, CatiaObjectRecord};

const CHART_TYPE: u16 = 0x07e0;

/// Read a support chart where the nine-control program did not place the sketch.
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
        if name == "SketchSupport" {
            charts.extend(chart(entity));
        }
    }
    if sketch.frame.is_none() {
        if let [frame] = charts.as_slice() {
            sketch.frame = Some(*frame);
        }
    }
    // Point, line, construction, and profile membership stay unread.
    sketch.geometry_unread = true;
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
    let kind = View::u16_le_at(payload, at + 1);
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
                let number = View::f64_le_at(payload, at + 1)?;
                if !number.is_finite() {
                    return None;
                }
                *value = number;
                at = at.checked_add(9)?;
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
